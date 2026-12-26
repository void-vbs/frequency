//! A phone without a phone: pairs with the desktop app and streams a tone or a
//! WAV file. The identity and the PC are kept in a file, to test reconnecting.
//!
//! cargo run --release -p frequency-core --example fake-phone -- "frequency://pair?..." [--wav file.wav] [--tone 440] [--seconds 30]
//! cargo run --release -p frequency-core --example fake-phone -- reconnect

use frequency_core::crypto::Identity;
use frequency_core::pairing::PairingUri;
use frequency_core::sender::{KnownPc, Sender, SenderConfig, SenderEvent, Target, parse_address};
use frequency_core::{FRAME, SAMPLE_RATE};
use std::time::{Duration, Instant};

type Error = Box<dyn std::error::Error>;

fn main() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let target = args.next().ok_or("pass the frequency:// address, or \"reconnect\"")?;
    let (mut wav, mut tone, mut seconds) = (None, 440.0, f64::MAX);
    while let Some(option) = args.next() {
        let value = args.next().ok_or("option without a value")?;
        match option.as_str() {
            "--wav" => wav = Some(read_wav(&value)?),
            "--tone" => tone = value.parse()?,
            "--seconds" => seconds = value.parse()?,
            _ => return Err(format!("unknown option {option}").into()),
        }
    }

    let store = std::env::temp_dir().join("frequency-fake-phone.bin");
    let saved = std::fs::read(&store).ok();
    let identity = saved.as_ref().and_then(|s| Identity::from_bytes(s.get(..64)?));
    let identity = identity.map_or_else(Identity::generate, Ok)?;
    let target = if target == "reconnect" {
        let saved = saved.as_ref().filter(|s| s.len() > 96).ok_or("nothing saved: pair first")?;
        let address = parse_address(std::str::from_utf8(&saved[96..])?);
        Target::Known(KnownPc { key: saved[64..96].try_into()?, address })
    } else {
        Target::Pair(PairingUri::parse(&target).ok_or("that is not a pairing address")?)
    };

    let sender = Sender::start(SenderConfig {
        identity: identity.clone(),
        name: "Fake phone".into(),
        target,
        muted: false,
    })?;
    sender.set_battery(Some(77));
    let start = Instant::now();
    let mut frame = 0_u64;
    while start.elapsed().as_secs_f64() < seconds {
        frame += 1;
        let due = start + Duration::from_millis(frame * 10);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let samples = std::array::from_fn(|i| {
            let n = frame as usize * FRAME + i;
            match &wav {
                Some(wav) => wav[n % wav.len()],
                None => {
                    let angle = std::f64::consts::TAU * tone * n as f64 / f64::from(SAMPLE_RATE);
                    (angle.sin() * 6000.0) as i16
                }
            }
        });
        sender.push_frame(&samples);
        while let Some(event) = sender.next_event(Duration::ZERO) {
            println!("{event:?}");
            if let SenderEvent::Connected { key, address, .. } = &event {
                let mut out = identity.to_bytes().to_vec();
                out.extend(key);
                out.extend(address.to_string().bytes());
                std::fs::write(&store, out)?;
            }
            if matches!(event, SenderEvent::Ended(_)) {
                return Ok(());
            }
        }
        if frame.is_multiple_of(500) {
            println!("{} s, round trip {:?} ms", frame / 100, sender.rtt_ms());
        }
    }
    Ok(())
}

fn read_wav(path: &str) -> Result<Vec<i16>, Error> {
    let mut wav = hound::WavReader::open(path)?;
    let spec = wav.spec();
    if spec.sample_rate != SAMPLE_RATE || spec.bits_per_sample != 16 {
        return Err("use a 16-bit WAV at 48 kHz".into());
    }
    let samples: Vec<i16> = wav.samples::<i16>().step_by(spec.channels.into()).collect::<Result<_, _>>()?;
    if samples.is_empty() { Err("the file is empty".into()) } else { Ok(samples) }
}
