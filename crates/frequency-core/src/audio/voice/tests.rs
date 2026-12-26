use super::shift::DELAY;
use super::*;
use crate::SAMPLE_RATE;
use std::f32::consts::{PI, TAU};

const BLOCK: usize = 120;

/// A sung vowel: pulses of the vocal cords through three resonances.
fn vowel(hertz: impl Fn(f32) -> f32, formants: [f32; 3], seconds: f32) -> Vec<f32> {
    let mut states = [[0.0_f32; 2]; 3];
    let mut phase = 0.0_f32;
    let mut out: Vec<f32> = (0..(seconds * SAMPLE_RATE as f32) as usize)
        .map(|i| {
            phase = (phase + hertz(i as f32 / SAMPLE_RATE as f32) / SAMPLE_RATE as f32).fract();
            // Opens slowly and closes fast, like the real ones.
            let mut x =
                if phase < 0.6 { (PI * phase / 0.6).sin().powi(2) * (phase * 4.0) } else { 0.0 } - 0.4;
            for (state, f) in states.iter_mut().zip(formants) {
                let r = (-PI * 90.0 / SAMPLE_RATE as f32).exp();
                let (a1, a2) = (2.0 * r * (TAU * f / SAMPLE_RATE as f32).cos(), -r * r);
                let y = (1.0 - a1 - a2) * x + a1 * state[0] + a2 * state[1];
                *state = [y, state[0]];
                x = y;
            }
            x
        })
        .collect();
    let peak = out.iter().fold(0.0_f32, |p, v| p.max(v.abs()));
    out.iter_mut().for_each(|v| *v *= 0.3 / peak);
    out
}

const AH: [f32; 3] = [700.0, 1200.0, 2600.0];

fn settings(preset: Preset) -> VoiceSettings {
    VoiceSettings { preset, ..VoiceSettings::default() }
}

fn run(voice: &mut Voice, input: &[f32]) -> Vec<f32> {
    let mut data = input.to_vec();
    data.chunks_mut(BLOCK).for_each(|b| voice.process(b));
    data
}

fn change(input: &[f32], settings: VoiceSettings) -> Vec<f32> {
    let mut voice = Voice::default();
    voice.set(settings);
    run(&mut voice, input)
}

/// Pitch measured in another way than the code under test: the first strong
/// peak of the whole signal's autocorrelation.
fn pitch_of(samples: &[f32]) -> f32 {
    let samples: Vec<f32> = samples.as_chunks::<2>().0.iter().map(|p| p[0] + p[1]).collect();
    let mean = samples.iter().sum::<f32>() / samples.len() as f32;
    let like = |lag: usize| -> f32 {
        samples.iter().zip(&samples[lag..]).map(|(a, b)| (a - mean) * (b - mean)).sum::<f32>()
            / (samples.len() - lag) as f32
    };
    let scores: Vec<f32> = (0..700).map(like).collect();
    let best = scores[24..].iter().copied().fold(0.0, f32::max);
    let lag = (24..699)
        .find(|&l| scores[l] > best * 0.9 && scores[l] >= scores[l - 1] && scores[l] >= scores[l + 1])
        .unwrap_or(24);
    let (a, b, c) = (scores[lag - 1], scores[lag], scores[lag + 1]);
    SAMPLE_RATE as f32 / 2.0 / (lag as f32 + 0.5 * (a - c) / (a - 2.0 * b + c))
}

fn semitones(from: f32, to: f32) -> f32 {
    12.0 * (to / from).log2()
}

fn power_at(samples: &[f32], hertz: f32) -> f32 {
    let (mut re, mut im) = (0.0_f64, 0.0_f64);
    for (i, s) in samples.iter().enumerate() {
        let window = 0.5 - 0.5 * (TAU * i as f32 / samples.len() as f32).cos();
        let angle = std::f64::consts::TAU * f64::from(hertz) * i as f64 / f64::from(SAMPLE_RATE);
        re += f64::from(s * window) * angle.cos();
        im += f64::from(s * window) * angle.sin();
    }
    ((re * re + im * im) / (samples.len() as f64).powi(2)) as f32
}

/// Centre of the energy between two frequencies.
fn center_of(samples: &[f32], low: f32, high: f32) -> f32 {
    let samples = &samples[..9600.min(samples.len())];
    let bins = (low / 5.0) as usize..(high / 5.0) as usize;
    let (sum, total) = bins.fold((0.0, 0.0), |(sum, total), bin| {
        let hertz = bin as f32 * 5.0;
        let power = power_at(samples, hertz);
        (sum + power * hertz, total + power)
    });
    sum / total
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt()
}

fn largest_step(samples: &[f32]) -> f32 {
    samples.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}

#[test]
fn off_is_bit_exact() {
    let mut input = vowel(|_| 120.0, AH, 0.2);
    input[7] = -0.0;
    input[9] = 1e-42;
    let output = change(&input, VoiceSettings { pitch: 5.0, formant: 3.0, ..settings(Preset::Natural) });
    assert!(input.iter().zip(&output).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn off_is_bit_exact_again_after_using_a_voice() {
    let input = vowel(|_| 120.0, AH, 0.5);
    for preset in Preset::ALL {
        let mut voice = Voice::default();
        voice.set(settings(preset));
        run(&mut voice, &input);
        voice.set(settings(Preset::Natural));
        run(&mut voice, &input);
        assert_eq!(voice.delay(), 0);
        let output = run(&mut voice, &input);
        assert!(input.iter().zip(&output).all(|(a, b)| a.to_bits() == b.to_bits()), "{preset:?}");
    }
}

#[test]
fn pitch_lands_where_expected() {
    for hertz in [85.0, 120.0, 180.0, 230.0] {
        let input = vowel(|_| hertz, AH, 1.0);
        for wanted in [-12.0_f32, -7.0, -3.0, 0.5, 4.0, 7.0, 12.0] {
            // High leaves the melody alone, so only the control moves it.
            let output =
                change(&input, VoiceSettings { pitch: wanted, intensity: 0.0, ..settings(Preset::High) });
            let got = pitch_of(&output[24_000..]);
            let off = semitones(hertz * (wanted / 12.0).exp2(), got);
            println!("{hertz} Hz {wanted:+} st: {got:.1} Hz, {:+.0} cents off", off * 100.0);
            assert!(off.abs() < 0.15, "{hertz} Hz {wanted:+}: {got}");
        }
    }
}

#[test]
fn every_voice_has_its_pitch() {
    for speaker in [110.0, 210.0] {
        let input = vowel(|_| speaker, AH, 1.0);
        for (preset, expected) in [
            (Preset::Deep, speaker * (-4.0_f32 / 12.0).exp2()),
            (Preset::High, speaker * (4.0_f32 / 12.0).exp2()),
            (Preset::Feminine, 205.0),
            (Preset::Anime, 300.0),
            (Preset::Squirrel, speaker * (11.0_f32 / 12.0).exp2()),
            (Preset::Giant, speaker * (-7.0_f32 / 12.0).exp2()),
            (Preset::Robot, 110.0),
            (Preset::Radio, speaker),
            (Preset::Telephone, speaker),
        ] {
            let got = pitch_of(&change(&input, settings(preset))[24_000..]);
            assert!(semitones(expected, got).abs() < 0.3, "{preset:?} from {speaker}: {got}, not {expected}");
        }
    }
}

#[test]
fn a_robot_has_no_melody() {
    let input = vowel(|t| 120.0 + 30.0 * (t * 9.0).sin(), AH, 1.5);
    let output = change(&input, settings(Preset::Robot));
    for part in output[24_000..].as_chunks::<9600>().0 {
        assert!(semitones(110.0, pitch_of(part)).abs() < 0.4, "{}", pitch_of(part));
    }
}

#[test]
fn formants_stay_when_the_pitch_moves_and_move_on_their_own() {
    // One resonance, so the centre of the energy says where it is.
    let input = vowel(|_| 110.0, [1500.0; 3], 1.0);
    let before = center_of(&input[24_000..], 600.0, 4000.0);
    let only = |pitch, formant| {
        let output =
            change(&input, VoiceSettings { pitch, formant, intensity: 0.0, ..settings(Preset::High) });
        center_of(&output[24_000..], 600.0, 4000.0)
    };
    for pitch in [-5.0, 5.0, 9.0] {
        let moved = semitones(before, only(pitch, 0.0));
        println!("pitch {pitch:+}: formant {moved:+.2} st");
        assert!(moved.abs() < 1.0, "{pitch}: {moved}");
    }
    for formant in [-4.0, 4.0] {
        let moved = semitones(before, only(0.0, formant));
        println!("formant {formant:+}: {moved:+.2} st");
        assert!((moved - formant).abs() < 1.0, "{formant}: {moved}");
    }
}

#[test]
fn with_nothing_to_change_the_shifter_is_almost_transparent() {
    let input = vowel(|t| 120.0 + 20.0 * (t * 6.0).sin(), AH, 1.0);
    let output = change(&input, VoiceSettings { intensity: 0.0, ..settings(Preset::High) });
    // The best alignment, since grains may settle within one period.
    let (from, len) = (24_000, 20_000);
    let error = (DELAY - 420..DELAY + 420)
        .map(|delay| {
            let error: Vec<f32> = (from..from + len).map(|i| output[i] - input[i - delay]).collect();
            rms(&error)
        })
        .fold(f32::MAX, f32::min);
    let db = 20.0 * (error / rms(&input[from..from + len])).log10();
    println!("error {db:.1} dB");
    assert!(db < -20.0, "{db}");
}

#[test]
fn consonants_keep_their_level_and_place() {
    let mut noise = Noise::default();
    let input: Vec<f32> = (0..48_000).map(|i| if i > 24_000 { noise.next() * 0.1 } else { 0.0 }).collect();
    let output = change(&input, settings(Preset::High));
    let level = 20.0 * (rms(&output[30_000..]) / rms(&input[30_000..])).log10();
    assert!(level.abs() < 3.0, "{level} dB");
    let start = output.iter().position(|v| v.abs() > 0.01).unwrap() as i64 - 24_000;
    assert!((start - DELAY as i64).abs() < 480, "starts after {start} samples");
}

#[test]
fn silence_stays_silent() {
    for preset in Preset::ALL {
        let mut voice = Voice::default();
        voice.set(settings(preset));
        assert!(run(&mut voice, &[0.0; 24_000]).iter().all(|v| *v == 0.0), "{preset:?}");
        run(&mut voice, &vowel(|_| 120.0, AH, 0.5));
        let tail = run(&mut voice, &vec![0.0; 48_000 * 6]);
        assert!(rms(&tail[48_000 * 5..]) < 1e-5, "{preset:?} keeps sounding");
    }
}

#[test]
fn neural_voices_without_their_file_are_the_natural_one() {
    let input = vowel(|_| 120.0, [700.0, 1200.0, 2600.0], 0.5);
    for preset in Preset::AI {
        assert_eq!(change(&input, settings(preset)), input);
    }
}

#[test]
fn nothing_breaks_it() {
    let mut noise = Noise::default();
    for preset in Preset::ALL {
        for (pitch, formant) in [(0.0, 0.0), (12.0, 6.0), (-12.0, -6.0), (f32::NAN, f32::INFINITY)] {
            let mut voice = Voice::default();
            voice.set(VoiceSettings { preset, pitch, formant, intensity: 1.0 });
            let mut input = vowel(|t| 60.0 + 540.0 * t, AH, 1.0);
            input.extend((0..24_000).map(|i| if i % 4000 < 2000 { noise.next() } else { 1.0 }));
            input.extend((0..4800).map(|i| if i / 50 % 2 == 0 { 1.0 } else { -1.0 }));
            if preset != Preset::Natural {
                input.extend([f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX]);
            }
            let output = run(&mut voice, &input);
            let peak = output.iter().fold(0.0_f32, |p, v| p.max(v.abs()));
            assert!(output.iter().all(|v| v.is_finite()) && peak < 12.0, "{preset:?}: {peak}");
        }
    }
}

#[test]
fn changing_voice_does_not_click() {
    let input = vowel(|_| 120.0, AH, 11.0);
    let mut parts = input.as_chunks::<19_200>().0.iter();
    let mut voice = Voice::default();
    // The steepest each voice is by itself, against the moment of the change.
    let mut calm = largest_step(&input);
    let mut worst = (0.0, Preset::Natural);
    for preset in Preset::ALL.into_iter().chain(Preset::ALL.into_iter().rev()) {
        voice.set(settings(preset));
        let output = run(&mut voice, parts.next().unwrap());
        let own = largest_step(&output[9600..]);
        let ratio = largest_step(&output[..9600]) / own.max(calm);
        calm = own;
        if ratio > worst.0 {
            worst = (ratio, preset);
        }
    }
    println!("steepest change: {:.2} times the voice itself, {:?}", worst.0, worst.1);
    assert!(worst.0 < 1.8, "{worst:?}");
}

#[test]
fn turning_the_controls_does_not_click() {
    let input = vowel(|_| 120.0, AH, 6.0);
    let mut voice = Voice::default();
    let mut all = Vec::new();
    for (i, part) in input.as_chunks::<4800>().0.iter().enumerate() {
        let turn = (i as f32 * 0.7).sin();
        voice.set(VoiceSettings {
            preset: Preset::Telephone,
            pitch: turn * 6.0,
            formant: turn * 3.0,
            intensity: 0.5 + turn / 2.0,
        });
        all.extend(run(&mut voice, part));
    }
    // Several times steeper would be a click. Higher formants alone add some.
    assert!(largest_step(&all) < largest_step(&input) * 3.5, "{}", largest_step(&all));
}

#[test]
fn quick_changes_end_in_the_last_voice() {
    let mut voice = Voice::default();
    for preset in Preset::ALL {
        voice.set(settings(preset));
        run(&mut voice, &[0.1; 240]);
    }
    voice.set(settings(Preset::Robot));
    run(&mut voice, &[0.1; 24_000]);
    assert!(voice.from == voice.to);
    assert_eq!(voice.delay(), DELAY);
    let Source::Engine(i) = voice.to else { panic!("off") };
    assert_eq!(voice.engines[i].preset, Preset::Robot);
}

#[test]
fn voices_are_about_as_loud_as_the_speaker() {
    let input = vowel(|t| 120.0 + 15.0 * (t * 5.0).sin(), AH, 1.5);
    for preset in Preset::ALL {
        // This vowel is almost empty where these two listen. Real speech is not.
        if matches!(preset, Preset::Radio | Preset::Telephone) {
            continue;
        }
        let output = change(&input, settings(preset));
        let level = 20.0 * (rms(&output[24_000..]) / rms(&input[24_000..])).log10();
        println!("{preset:?}: {level:+.1} dB");
        assert!(level.abs() < 5.0, "{preset:?}: {level}");
    }
}
