//! Opus, only as Frequency uses it: 10 ms of mono at 48 kHz in exactly
//! `OPUS_BYTES`. Everything `unsafe` about the codec stays in this file.
//!
//! - Its low-delay mode adds 2.5 ms.
//! - Every frame stands on its own, so a lost one does not spoil those after it.
//! - The size never changes. With a variable one, the length of the encrypted
//!   packets would tell a listener something about what is being said.

use crate::{FRAME, SAMPLE_RATE};
use std::ptr::{self, NonNull};
use unsafe_libopus::{
    OPUS_APPLICATION_RESTRICTED_LOWDELAY, OPUS_OK, OPUS_SET_BITRATE_REQUEST, OPUS_SET_COMPLEXITY_REQUEST,
    OPUS_SET_PREDICTION_DISABLED_REQUEST, OPUS_SET_VBR_REQUEST, OpusDecoder, OpusEncoder, opus_decode_float,
    opus_decoder_create, opus_decoder_destroy, opus_encode, opus_encoder_create, opus_encoder_ctl,
    opus_encoder_destroy,
};

/// 128 kbit/s, where a single voice is hard to tell from the original.
pub const OPUS_BYTES: usize = 160;
const BITRATE: i32 = (OPUS_BYTES * 8 * 100) as i32;
/// Of 10. More costs battery and is not heard at this bitrate.
const COMPLEXITY: i32 = 5;
/// First byte of every frame: low delay, all frequencies, 10 ms, mono, alone.
const TOC: u8 = 30 << 3;

pub type OpusFrame = [u8; OPUS_BYTES];

pub struct Encoder(NonNull<OpusEncoder>);

// SAFETY: the state is a block of memory that only its owner uses.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new() -> Option<Self> {
        let mut error = OPUS_OK;
        // SAFETY: plain values and a valid place for the error.
        let state = unsafe {
            opus_encoder_create(SAMPLE_RATE as i32, 1, OPUS_APPLICATION_RESTRICTED_LOWDELAY, &mut error)
        };
        let encoder = Self(NonNull::new(state)?);
        for (request, value) in [
            (OPUS_SET_VBR_REQUEST, 0),
            (OPUS_SET_BITRATE_REQUEST, BITRATE),
            (OPUS_SET_COMPLEXITY_REQUEST, COMPLEXITY),
            (OPUS_SET_PREDICTION_DISABLED_REQUEST, 1),
        ] {
            // SAFETY: the encoder is valid, and each of these takes one i32.
            if unsafe { opus_encoder_ctl!(encoder.0.as_ptr(), request, value) } != OPUS_OK {
                return None;
            }
        }
        Some(encoder)
    }

    pub fn encode(&mut self, samples: &[i16; FRAME]) -> Option<OpusFrame> {
        let mut out = [0; OPUS_BYTES];
        // SAFETY: `samples` holds the FRAME samples announced, and `out` the bytes.
        let len = unsafe {
            opus_encode(self.0.as_ptr(), samples.as_ptr(), FRAME as i32, out.as_mut_ptr(), OPUS_BYTES as i32)
        };
        (len == OPUS_BYTES as i32 && out[0] == TOC).then_some(out)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: created in `new` and destroyed only here.
        unsafe { opus_encoder_destroy(self.0.as_ptr()) }
    }
}

pub struct Decoder(NonNull<OpusDecoder>);

// SAFETY: as for the encoder.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Option<Self> {
        let mut error = OPUS_OK;
        // SAFETY: plain values and a valid place for the error.
        NonNull::new(unsafe { opus_decoder_create(SAMPLE_RATE as i32, 1, &mut error) }).map(Self)
    }

    /// `None` for anything our encoder does not make, without looking further.
    pub fn decode(&mut self, frame: &OpusFrame) -> Option<[f32; FRAME]> {
        if frame[0] != TOC {
            return None;
        }
        self.run(frame.as_ptr(), OPUS_BYTES as i32)
    }

    /// Steps over a frame that never came, so that the next one starts well.
    pub fn skip(&mut self) {
        self.run(ptr::null(), 0);
    }

    fn run(&mut self, data: *const u8, len: i32) -> Option<[f32; FRAME]> {
        let mut out = [0.0; FRAME];
        // SAFETY: `data` is null with length 0, which means a lost frame, or
        // points to `len` bytes; `out` has room for the FRAME samples allowed.
        let made =
            unsafe { opus_decode_float(self.0.as_ptr(), data, len, out.as_mut_ptr(), FRAME as i32, 0) };
        (made == FRAME as i32).then_some(out)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: created in `new` and destroyed only here.
        unsafe { opus_decoder_destroy(self.0.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Delay of the low-delay mode, in samples.
    const DELAY: usize = 120;

    fn voice(i: usize) -> i16 {
        let t = i as f64 * std::f64::consts::TAU / 48_000.0;
        let sum: f64 = (1..=20).map(|k| (t * 140.0 * f64::from(k)).sin() / f64::from(k)).sum();
        (sum * 8000.0) as i16
    }

    fn frame(n: usize) -> [i16; FRAME] {
        std::array::from_fn(|i| voice(n * FRAME + i))
    }

    /// Signal against the difference with the original, in dB.
    fn snr(n: usize, heard: &[f32; FRAME], from: usize) -> f64 {
        let (mut signal, mut noise) = (0.0, 0.0);
        for (i, heard) in heard.iter().enumerate().skip(from) {
            let real = f64::from(voice(n * FRAME + i - DELAY)) / 32768.0;
            signal += real * real;
            noise += (real - f64::from(*heard)).powi(2);
        }
        10.0 * (signal / noise).log10()
    }

    #[test]
    fn a_voice_survives_and_so_does_what_follows_a_loss() {
        let (mut encoder, mut decoder) = (Encoder::new().unwrap(), Decoder::new().unwrap());
        for n in 0..100 {
            let coded = encoder.encode(&frame(n)).unwrap();
            if (50..53).contains(&n) {
                decoder.skip();
                continue;
            }
            let heard = decoder.decode(&coded).unwrap();
            // The first samples after a loss blend with what was made up.
            let from = if n == 53 { 240 } else { 0 };
            if n > 1 {
                let snr = snr(n, &heard, from);
                assert!(snr > 20.0, "frame {n}: {snr:.1} dB");
            }
        }
    }

    #[test]
    fn garbage_is_survived() {
        let mut decoder = Decoder::new().unwrap();
        let mut x = 0x1234_5678_u32;
        for i in 0..20_000 {
            let mut frame: OpusFrame = std::array::from_fn(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            });
            if i % 8 != 0 {
                frame[0] = TOC;
            }
            if let Some(out) = decoder.decode(&frame) {
                assert!(out.iter().all(|s| s.is_finite()));
            } else {
                assert_ne!(frame[0], TOC);
            }
        }
    }
}
