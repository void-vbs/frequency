//! The networks are not in the repository. To check them against the original
//! implementation, `FREQUENCY_VOICES` is the file of voices and
//! `FREQUENCY_VOICES_REFERENCE` what the original gives for a recording:
//! `cargo test -p frequency-core neural -- --ignored`

use super::super::{Voice, VoiceSettings};
use super::model::File;
use super::*;

fn from_env(name: &str) -> Vec<u8> {
    std::fs::read(std::env::var(name).expect(name)).unwrap()
}

/// Size of the difference compared with the size of the original.
fn difference(ours: &[f32], original: &[f32]) -> f32 {
    let error: f32 = ours.iter().zip(original).map(|(a, b)| (a - b) * (a - b)).sum();
    (error / original.iter().map(|x| x * x).sum::<f32>()).sqrt()
}

#[test]
fn damaged_files_are_rejected() {
    for bytes in [&b""[..], b"1234567", &[255; 64], b"\x02\0\0\0\0\0\0\0{}", b"\x02\0\0\0\0\0\0\0[]"] {
        assert!(matches!(Neural::parse(bytes), Err(ModelError::Invalid | ModelError::Unsupported)));
    }
}

/// Something like speech: a buzz of 120 Hz with a melody, in syllables.
fn buzz(samples: usize) -> Vec<f32> {
    let mut phase = 0.0_f32;
    (0..samples)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            phase = (phase + (120.0 + 15.0 * (3.0 * t).sin()) / 48_000.0).fract();
            let sound: f32 =
                (1..20).map(|k| (std::f32::consts::TAU * phase * k as f32).sin() / k as f32).sum();
            0.12 * sound * (0.6 + 0.4 * (std::f32::consts::TAU * 4.0 * t).sin())
        })
        .collect()
}

fn voice(preset: Preset) -> VoiceSettings {
    VoiceSettings { preset, ..VoiceSettings::default() }
}

#[test]
#[ignore = "needs the file of voices"]
fn a_slow_pc_gets_its_natural_voice_back() {
    let mut chain = Voice::default();
    chain.set_neural(Some(Box::new(Neural::parse(&from_env("FREQUENCY_VOICES")).ok().unwrap())));
    chain.set(voice(Preset::AiGirl));
    let input = buzz(96_000);
    let mut output = input.clone();
    for (i, block) in output.chunks_mut(120).enumerate() {
        if i == 400 {
            assert_eq!(chain.delay(), DELAY);
            chain.neural.as_mut().unwrap().load = 40.0;
        }
        chain.process(block);
    }
    assert!(chain.too_slow());
    assert_eq!(chain.delay(), 0);
    assert_ne!(output[24_000..40_000], input[24_000..40_000]);
    assert_eq!(output[60_000..], input[60_000..]);
    // Choosing another one tries again.
    chain.set(voice(Preset::AiBoy));
    chain.process(&mut [0.0; 120]);
    assert!(!chain.too_slow());
    assert_eq!(chain.delay(), DELAY);
}

#[test]
#[ignore = "needs the file of voices"]
fn neural_voices_behave() {
    let mut chain = Voice::default();
    chain.set_neural(Some(Box::new(Neural::parse(&from_env("FREQUENCY_VOICES")).ok().unwrap())));
    let mut run = |preset, input: &[f32]| {
        chain.set(voice(preset));
        let mut output = input.to_vec();
        output.chunks_mut(120).for_each(|b| chain.process(b));
        output
    };
    let peak = |x: &[f32]| x.iter().fold(0.0_f32, |a, b| a.max(b.abs()));
    let jump = |x: &[f32]| x.windows(2).fold(0.0_f32, |a, w| a.max((w[1] - w[0]).abs()));

    let silence = run(Preset::AiGirl, &[0.0; 96_000]);
    assert!(peak(&silence) < 1e-4, "silence gives {}", peak(&silence));
    for size in [1e-6, 1.0, 4.0, f32::NAN] {
        let input: Vec<f32> = buzz(48_000).iter().map(|x| x * size * 8.0).collect();
        let output = run(Preset::AiAnime, &input);
        assert!(output[24_000..].iter().all(|x| x.is_finite() && x.abs() <= 4.0), "size {size}");
    }

    // Changing voice makes no jump that the voices do not have already.
    let input = buzz(480_000);
    let order = [
        Preset::Natural,
        Preset::AiGirl,
        Preset::AiNarrator,
        Preset::Robot,
        Preset::AiAnime,
        Preset::Natural,
        Preset::AiBoy,
        Preset::Cave,
        Preset::AiGirl,
        Preset::Natural,
    ];
    let steady = order.iter().map(|&p| (0..2).map(|_| jump(&run(p, &input[..48_000])[..])).last().unwrap());
    let steady = steady.fold(0.0, f32::max);
    let changes =
        order.iter().zip(input.chunks(48_000)).map(|(&p, part)| jump(&run(p, part))).fold(0.0, f32::max);
    println!("largest step: {steady} alone, {changes} when changing");
    assert!(changes < steady * 1.5);
}

#[test]
#[ignore = "needs the file of voices"]
#[allow(unused_unsafe)]
fn networks_match_the_original() {
    let mut neural = Neural::parse(&from_env("FREQUENCY_VOICES")).ok().unwrap();
    let bytes = from_env("FREQUENCY_VOICES_REFERENCE");
    let file = File::parse(&bytes).unwrap();
    let get = |name: &str, shape: &[usize]| file.numbers(name, shape).unwrap();
    const N: usize = 200;
    let wav = get("wav", &[N * STEP]);
    let (phones, energies) = (get("phone", &[N, 128]), get("energy", &[N]));
    let (bins, doubts) = (get("pitch", &[N]), get("features", &[N, 3]));
    // The first step ends 200 samples into its 160.
    let mut padded = vec![0.0; HEARD - 200];
    padded.extend(&wav);
    padded.resize(padded.len() + 400, 0.0);
    let (mut voiced, mut phone, mut same_pitch, mut worst_doubt) = (0, Vec::new(), 0, 0.0_f32);
    for t in 0..N {
        neural.heard.copy_from_slice(&padded[t * STEP..t * STEP + HEARD]);
        // SAFETY: the file was accepted.
        let (now, energy, tune) = unsafe { neural.listen() };
        phone.extend(now);
        if t >= 3 {
            assert!((energy - energies[t - 1]).abs() < 1e-3, "energy at {t}: {energy} {}", energies[t - 1]);
            // Where it is not sure, as in silence, any of many equals may win.
            if tune.sure > 0.7 {
                voiced += 1;
                same_pitch += usize::from((tune.bin as f32 - bins[t - 2]).abs() <= 1.0);
            }
            for (a, b) in tune.doubts[..1].iter().zip(&doubts[(t - 2) * 3..]) {
                worst_doubt = worst_doubt.max((a - b).abs());
            }
        }
    }
    let error = difference(&phone, &phones);
    println!("phones {error}, same pitch {same_pitch} of {voiced}, voicing {worst_doubt}");
    assert!(error < 0.01 && voiced > 50 && same_pitch == voiced && worst_doubt < 0.05);

    let inputs = get("h", &[N, 256]);
    let originals = [get("ir", &[N, 512]), get("ap", &[N, 240]), get("pf", &[N, 512])];
    let mut ours = [Vec::new(), Vec::new(), Vec::new()];
    for (t, x) in inputs.chunks(256).enumerate() {
        // SAFETY: as before.
        let shapes = unsafe { neural.shape(x) };
        // The original starts from silence and this from two steps before it,
        // which the filters take a second to forget.
        if t >= 120 {
            for ((ours, shape), size) in ours.iter_mut().zip(shapes).zip([512, 240, 512]) {
                ours.extend(&shape[..size]);
            }
        }
    }
    for (ours, original) in ours.iter().zip(&originals) {
        let error = difference(ours, &original[118 * original.len() / N..]);
        println!("shape {error}");
        assert!(error < 0.002);
    }
}
