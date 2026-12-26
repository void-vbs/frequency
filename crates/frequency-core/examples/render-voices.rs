//! Runs a recording through every voice, to listen to them and to measure what
//! they cost: `cargo run --release --example render-voices -- in.wav folder`
//! With the file of neural voices as a third argument, only those are used.
//! The recording has to be a 48 kHz WAV file.

use frequency_core::audio::chain::{Chain, SHORT_BLOCK};
use frequency_core::audio::voice::{Neural, Preset, VoiceSettings};
use frequency_core::{FRAME, SAMPLE_RATE};
use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(input), Some(folder)) = (arguments.next(), arguments.next()) else {
        return Err("usage: render-voices <in.wav> <folder> [voices]".into());
    };
    let voices = arguments.next().map(std::fs::read).transpose()?;
    let presets = if voices.is_some() { &Preset::AI[..] } else { &Preset::ALL[..] };
    let mut wav = hound::WavReader::open(&input)?;
    let spec = wav.spec();
    if spec.sample_rate != SAMPLE_RATE {
        return Err("the file must be at 48 kHz".into());
    }
    let mut samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let full = (1_u32 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>().map(|s| s.map(|s| s as f32 / full)).collect::<Result<_, _>>()?
        }
    };
    samples = samples.chunks(spec.channels.into()).map(|c| c[0]).collect();
    // Room for the tail of the echoes, in whole blocks.
    samples.resize(samples.len().next_multiple_of(SHORT_BLOCK) + SAMPLE_RATE as usize, 0.0);

    std::fs::create_dir_all(&folder)?;
    let stem = Path::new(&input).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let before = loudness(&samples);
    println!("{:<10} {:>9} {:>9} {:>12} {:>12}", "voice", "loudness", "peak", "us per 10 ms", "worst 2.5 ms");
    for &preset in presets {
        let mut chain = Chain::default();
        if let Some(bytes) = &voices {
            let start = Instant::now();
            chain.set_neural(Some(Box::new(Neural::parse(bytes).map_err(|e| format!("{e:?}"))?)));
            println!("loaded in {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
        }
        chain.set_voice(VoiceSettings { preset, ..VoiceSettings::default() });
        let mut output = samples.clone();
        let mut worst = 0.0_f64;
        let start = Instant::now();
        for block in output.chunks_mut(SHORT_BLOCK) {
            let start = Instant::now();
            chain.process(block);
            worst = worst.max(start.elapsed().as_secs_f64());
        }
        let each = start.elapsed().as_secs_f64() / (output.len() / FRAME) as f64;
        let peak = output.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
        println!(
            "{:<10} {:>+6.1} dB {:>9.3} {:>12.1} {:>12.1}",
            format!("{preset:?}"),
            loudness(&output) - before,
            peak,
            each * 1e6,
            worst * 1e6
        );
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let name = format!("{stem}-{preset:?}.wav").to_lowercase();
        let mut wav = hound::WavWriter::create(Path::new(&folder).join(name), spec)?;
        for sample in output {
            wav.write_sample((sample * 32767.0).round() as i16)?;
        }
        wav.finalize()?;
    }
    Ok(())
}

/// Level in dB of the frames that hold speech, weighted roughly like the ear.
fn loudness(samples: &[f32]) -> f32 {
    let (mut low, mut last) = (0.0, 0.0);
    let weighted: Vec<f32> = samples
        .iter()
        .map(|&s| {
            low += 0.03 * (s - low);
            let high = s - low;
            let out = high + 0.5 * (high - last);
            last = high;
            out
        })
        .collect();
    let mut energies: Vec<f32> =
        weighted.chunks(FRAME * 2).map(|c| c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).collect();
    energies.sort_by(f32::total_cmp);
    let loud = &energies[energies.len() / 2..];
    10.0 * (loud.iter().sum::<f32>() / loud.len() as f32).log10()
}
