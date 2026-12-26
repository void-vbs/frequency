//! Noise suppression, voice changer, volume, limiter and level meter.

use super::from_db;
use super::voice::{Neural, Voice, VoiceSettings};
use crate::{FRAME, SAMPLE_RATE};
use nnnoiseless::DenoiseState;

/// -1 dBFS.
pub const CEILING: f32 = 0.891_250_9;
const LOOKAHEAD: usize = 96;
/// Volume changes take 20 ms.
const GAIN_STEP: f32 = 1.0 / (SAMPLE_RATE as f32 * 0.02);

/// Samples worked on at a time: short when possible, a whole frame for RNNoise.
pub const SHORT_BLOCK: usize = 120;

pub struct Chain {
    denoiser: Denoiser,
    voice: Voice,
    /// Linear gain now, and where it is going.
    gain: f32,
    volume: f32,
    muted: bool,
    limiter: Limiter,
    pub meter: Meter,
}

impl Default for Chain {
    fn default() -> Self {
        Self {
            denoiser: Denoiser::default(),
            voice: Voice::default(),
            gain: 1.0,
            volume: 1.0,
            muted: false,
            limiter: Limiter::new(),
            meter: Meter::default(),
        }
    }
}

impl Chain {
    pub fn set_gain_db(&mut self, db: f32) {
        self.volume = if db == 0.0 { 1.0 } else { from_db(db.clamp(-20.0, 20.0)) };
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    pub fn set_noise_suppression(&mut self, on: bool) {
        self.denoiser.wanted = on;
    }

    pub fn set_voice(&mut self, settings: VoiceSettings) {
        self.voice.set(settings);
    }

    pub fn set_neural(&mut self, neural: Option<Box<Neural>>) {
        self.voice.set_neural(neural);
    }

    pub fn voice_too_slow(&self) -> bool {
        self.voice.too_slow()
    }

    /// Part of one core that the neural voice uses.
    pub fn voice_load(&self) -> f32 {
        self.voice.load()
    }

    /// Milliseconds that the current voice adds.
    pub fn voice_ms(&self) -> f32 {
        self.voice.delay() as f32 * 1000.0 / SAMPLE_RATE as f32
    }

    pub fn block_size(&self) -> usize {
        if self.denoiser.idle() { SHORT_BLOCK } else { FRAME }
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        self.denoiser.process(samples);
        self.voice.process(samples);
        let target = if self.muted { 0.0 } else { self.volume };
        for sample in samples {
            // Proportional steps keep loud and quiet changes equally smooth.
            let step = GAIN_STEP * self.gain.max(target).max(0.1);
            self.gain += (target - self.gain).clamp(-step, step);
            let loud = *sample * self.gain;
            *sample = self.limiter.process(loud);
            self.meter.add(loud, *sample);
        }
    }
}

/// RNNoise, with a crossfade when switching so that it never clicks.
struct Denoiser {
    wanted: bool,
    state: Option<Box<DenoiseState<'static>>>,
    /// Frames since it was switched on; the first ones are not usable.
    warm: u32,
    mix: f32,
}

impl Default for Denoiser {
    fn default() -> Self {
        Self { wanted: false, state: None, warm: 0, mix: 0.0 }
    }
}

impl Denoiser {
    const WARM_UP: u32 = 5;

    fn idle(&self) -> bool {
        !self.wanted && self.state.is_none()
    }

    fn process(&mut self, samples: &mut [f32]) {
        if self.idle() {
            return;
        }
        // The block size changes a block after the switch.
        let Ok(input) = <&mut [f32; FRAME]>::try_from(samples) else { return };
        let state = self.state.get_or_insert_with(DenoiseState::new);
        let scaled = input.map(|s| s * 32768.0);
        let mut clean = [0.0; FRAME];
        state.process_frame(&mut clean, &scaled);
        self.warm = (self.warm + 1).min(Self::WARM_UP);
        let target = if self.wanted && self.warm == Self::WARM_UP { 1.0 } else { 0.0 };
        for (sample, clean) in input.iter_mut().zip(clean) {
            let step = 1.0 / FRAME as f32;
            self.mix = (self.mix + (target - self.mix).clamp(-step, step)).clamp(0.0, 1.0);
            *sample += (clean / 32768.0 - *sample) * self.mix;
        }
        if !self.wanted && self.mix == 0.0 {
            self.state = None;
            self.warm = 0;
        }
    }
}

/// Look-ahead peak limiter. Under the ceiling it only delays by 2 ms.
///
/// The gain is a moving average of a sliding minimum, so it always reaches the
/// needed value before the peak does and never overshoots.
struct Limiter {
    delay: [f32; LOOKAHEAD],
    /// Needed gain of the last samples, for the sliding minimum.
    needed: [f32; LOOKAHEAD + 1],
    average: [f32; LOOKAHEAD],
    sum: f64,
    at: usize,
    needed_at: usize,
    /// Samples in `needed` below 1; when zero there is nothing to search.
    active: usize,
    held: f32,
}

impl Limiter {
    /// About 100 ms to recover.
    const RELEASE: f32 = 1.0 / (SAMPLE_RATE as f32 * 0.1);

    fn new() -> Self {
        Self {
            delay: [0.0; LOOKAHEAD],
            needed: [1.0; LOOKAHEAD + 1],
            average: [1.0; LOOKAHEAD],
            sum: LOOKAHEAD as f64,
            at: 0,
            needed_at: 0,
            active: 0,
            held: 1.0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let input = if input.is_finite() { input } else { 0.0 };
        let level = input.abs();
        let needed = if level > CEILING { CEILING / level } else { 1.0 };
        let old = std::mem::replace(&mut self.needed[self.needed_at], needed);
        self.active += usize::from(needed < 1.0);
        self.active -= usize::from(old < 1.0);
        self.needed_at = (self.needed_at + 1) % self.needed.len();

        let minimum = if self.active == 0 { 1.0 } else { self.needed.iter().copied().fold(1.0, f32::min) };
        let recovering = self.held + (1.0 - self.held) * Self::RELEASE;
        self.held = minimum.min(if recovering > 0.99999 { 1.0 } else { recovering });

        let old = std::mem::replace(&mut self.average[self.at], self.held);
        self.sum += f64::from(self.held) - f64::from(old);
        let gain = (self.sum / LOOKAHEAD as f64) as f32;
        let output = std::mem::replace(&mut self.delay[self.at], input);
        self.at = (self.at + 1) % LOOKAHEAD;
        // The clamp only catches rounding.
        (output * gain).clamp(-CEILING, CEILING)
    }
}

/// Collects levels until somebody reads them.
#[derive(Default)]
pub struct Meter {
    peak: f32,
    loudest_before_limiter: f32,
    energy: f64,
    count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub peak_db: f32,
    pub rms_db: f32,
    pub clipping: bool,
}

impl Default for Levels {
    fn default() -> Self {
        Self { peak_db: -100.0, rms_db: -100.0, clipping: false }
    }
}

impl Meter {
    fn add(&mut self, before: f32, after: f32) {
        self.loudest_before_limiter = self.loudest_before_limiter.max(before.abs());
        self.peak = self.peak.max(after.abs());
        self.energy += f64::from(after * after);
        self.count += 1;
    }

    pub fn take(&mut self) -> Levels {
        let meter = std::mem::take(self);
        Levels {
            peak_db: super::to_db(meter.peak),
            rms_db: super::to_db((meter.energy / f64::from(meter.count.max(1))).sqrt() as f32),
            clipping: meter.loudest_before_limiter >= 0.999,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(len: usize, amplitude: f32) -> Vec<f32> {
        (0..len).map(|i| amplitude * (i as f32 * 0.0713).sin()).collect()
    }

    #[test]
    fn does_nothing_when_there_is_nothing_to_do() {
        let input = tone(4800, 0.85);
        let mut output = input.clone();
        let mut chain = Chain::default();
        output.chunks_mut(SHORT_BLOCK).for_each(|b| chain.process(b));
        assert_eq!(output[LOOKAHEAD..], input[..4800 - LOOKAHEAD]);
    }

    #[test]
    fn limiter_never_passes_the_ceiling_nor_clicks() {
        let mut limiter = Limiter::new();
        let mut last_gain = 1.0_f32;
        for i in 0..48_000 {
            // A steady tone with sudden loud bursts.
            let amplitude = if i / 3000 % 2 == 1 { 6.0 } else { 0.5 };
            let out = limiter.process(amplitude * (i as f32 * 0.05).sin());
            assert!(out.abs() <= CEILING);
            let gain = (limiter.sum / LOOKAHEAD as f64) as f32;
            assert!((gain - last_gain).abs() < 0.02, "gain jumped at {i}");
            last_gain = gain;
        }
        // Without the clamp it already stays under.
        assert!(limiter.process(f32::NAN).is_finite());
    }

    #[test]
    fn gain_and_mute_are_smooth() {
        let mut chain = Chain::default();
        let run = |chain: &mut Chain| {
            let mut block = vec![0.1; 4800];
            chain.process(&mut block);
            let step = block.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(step < 0.003, "{step}");
            block[4799]
        };
        // The very first block includes the limiter's empty delay line.
        chain.process(&mut [0.1; LOOKAHEAD]);
        chain.set_gain_db(12.0);
        assert!((run(&mut chain) - 0.398).abs() < 0.01);
        chain.set_muted(true);
        assert_eq!(run(&mut chain), 0.0);
        chain.set_muted(false);
        chain.set_gain_db(0.0);
        assert!((run(&mut chain) - 0.1).abs() < 1e-6);
    }

    #[test]
    fn noise_suppression_removes_noise_and_switches_cleanly() {
        // Dull noise, like a fan or a room, which is what the model knows.
        let (mut x, mut low) = (1_u32, 0.0);
        let mut noise = |len: usize| -> Vec<f32> {
            (0..len)
                .map(|_| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    low += 0.05 * ((x as f32 / u32::MAX as f32 - 0.5) * 0.1 - low);
                    low
                })
                .collect()
        };
        let rms = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
        let mut chain = Chain::default();
        let mut run = |chain: &mut Chain| {
            let mut data = noise(FRAME * 200);
            data.chunks_mut(FRAME).for_each(|b| chain.process(b));
            rms(&data[FRAME * 100..])
        };
        let before = run(&mut chain);
        chain.set_noise_suppression(true);
        assert_eq!(chain.block_size(), FRAME);
        let during = run(&mut chain);
        println!("noise: {:.1} dB", 20.0 * (during / before).log10());
        assert!(during < before * 0.3);
        chain.set_noise_suppression(false);
        assert!((run(&mut chain) - before).abs() < before * 0.1);
        assert_eq!(chain.block_size(), SHORT_BLOCK);
    }

    #[test]
    fn meter_reads_and_resets() {
        let mut chain = Chain::default();
        chain.process(&mut tone(4800, 0.5));
        let levels = chain.meter.take();
        assert!((levels.peak_db + 6.0).abs() < 0.2);
        assert!((levels.rms_db + 9.0).abs() < 0.3);
        assert!(!levels.clipping);
        chain.process(&mut tone(480, 1.5));
        assert!(chain.meter.take().clipping);
        assert_eq!(Meter::default().take(), Levels::default());
    }
}
