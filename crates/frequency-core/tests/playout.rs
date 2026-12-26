//! Runs the jitter buffer against a simulated phone, network and sound device
//! in simulated time, so minutes of audio take a moment and nothing depends on
//! how busy the computer is.

mod common;

use common::{Random, largest_step, window_snrs};
use frequency_core::FRAME;
use frequency_core::audio::jitter::{BufferMode, Playout};
use std::f64::consts::TAU;

struct Simulation {
    mode: BufferMode,
    seconds: f64,
    drift_ppm: f64,
    /// Network delay in ms of a frame, or `None` when it is lost.
    network: Box<dyn FnMut(u32) -> Option<f64>>,
    source: Box<dyn Fn(usize) -> f32>,
    muted: std::ops::Range<u32>,
    /// When a new sound device takes 40 ms at once, in seconds.
    gulps: Vec<f64>,
}

impl Default for Simulation {
    fn default() -> Self {
        Self {
            mode: BufferMode::Balanced,
            seconds: 10.0,
            drift_ppm: 0.0,
            network: Box::new(|_| Some(3.0)),
            source: Box::new(tone),
            muted: 0..0,
            gulps: vec![],
        }
    }
}

const TONE: f64 = 997.0;

fn tone(i: usize) -> f32 {
    (0.5 * (TAU * TONE * i as f64 / 48_000.0).sin()) as f32
}

struct Outcome {
    audio: Vec<f32>,
    /// Buffered ms, once per second.
    buffered: Vec<f32>,
    playout: Playout,
}

impl Simulation {
    fn run(mut self) -> Outcome {
        let mut arrivals: Vec<(f64, u32)> = Vec::new();
        for frame in 0..(self.seconds * 100.0) as u32 {
            if self.muted.contains(&frame) && frame > self.muted.start + 2 {
                continue;
            }
            let sent = f64::from(frame + 1) * 10.0 / (1.0 + self.drift_ppm * 1e-6);
            arrivals.extend((self.network)(frame).map(|delay| (sent + delay, frame)));
        }
        arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut arrivals = arrivals.into_iter().peekable();

        let mut playout = Playout::new(self.mode);
        let (mut rendered, mut played) = (0_usize, 0_usize);
        let (mut audio, mut buffered) = (Vec::new(), Vec::new());
        // The device asks every 10 ms, our thread wakes up every 2 ms.
        for tick in 0..(self.seconds * 500.0) as usize {
            let now = tick as f64 * 2.0;
            let last_callback = (tick / 5) as f64 * 10.0;
            if tick % 5 == 0 && rendered >= played + FRAME {
                played += FRAME;
            }
            if self.gulps.iter().any(|at| (at * 500.0) as usize == tick) {
                playout.output_changed();
                let mut block = [0.0; 1920];
                playout.render(&mut block, (rendered - played) as f64);
                rendered += block.len();
                played += block.len();
                audio.extend(block);
            }
            let lead = |at: f64| (rendered - played) as f64 - (at - last_callback) * 48.0;
            while let Some((at, frame)) = arrivals.next_if(|a| a.0 <= now) {
                let samples = std::array::from_fn(|i| (self.source)(frame as usize * FRAME + i));
                playout.push(frame, self.muted.contains(&frame), &samples, lead(at));
            }
            while rendered - played < FRAME + 144 {
                let lead = (rendered - played) as f64 - (now - last_callback) * 48.0;
                let mut block = [0.0; 120];
                playout.render(&mut block, lead);
                rendered += block.len();
                audio.extend(block);
            }
            if tick % 500 == 499 {
                buffered.push(playout.stats().buffered_ms);
            }
        }
        Outcome { audio, buffered, playout }
    }
}

#[test]
fn a_perfect_link_is_bit_exact() {
    for mode in [BufferMode::Low, BufferMode::Balanced, BufferMode::Stable] {
        // Loud wide-band noise: any filtering at all would show.
        let source = |i: usize| ((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 48) as f32 / 65536.0 - 0.5;
        let out = Simulation { mode, source: Box::new(source), ..Default::default() }.run();
        let input: Vec<f32> = (0..480_000).map(source).collect();
        // Skip the 5 ms fade-in at the start.
        let probe = &input[4800..4900];
        let at = out.audio.windows(100).position(|w| w == probe).expect("exact copy");
        let len = out.audio.len() - at;
        assert!(len > 400_000);
        assert_eq!(out.audio[at..], input[4800..4800 + len], "{mode:?}");
        println!("{mode:?}: buffered {:.1} ms, exact", out.buffered.last().unwrap());
    }
}

#[test]
fn clock_drift_is_inaudible_and_does_not_accumulate() {
    for drift_ppm in [-200.0, 200.0] {
        let out = Simulation { seconds: 120.0, drift_ppm, ..Default::default() }.run();
        let snrs = window_snrs(&out.audio[96_000..], TONE);
        let stats = out.playout.stats();
        println!(
            "{drift_ppm} ppm: worst SNR {:.1} dB, median {:.1} dB, {stats:?}, buffer {:?}",
            snrs[0],
            snrs[snrs.len() / 2],
            &out.buffered[..12]
        );
        assert!(snrs[0] > 60.0);
        assert_eq!(stats.loss_pct, 0.0);
        assert!((f64::from(stats.correction_ppm) - drift_ppm).abs() < 5.0);
        assert!(out.buffered.iter().all(|b| (b - 40.0).abs() < 3.0), "{:?}", out.buffered);
    }
}

#[test]
fn high_frequencies_survive_drift() {
    let high = |i: usize| (0.5 * (TAU * 15_000.0 * i as f64 / 48_000.0).sin()) as f32;
    let out =
        Simulation { seconds: 30.0, drift_ppm: 150.0, source: Box::new(high), ..Default::default() }.run();
    let snrs = window_snrs(&out.audio[96_000..], 15_000.0);
    println!("15 kHz: worst {:.1} dB, median {:.1} dB", snrs[0], snrs[snrs.len() / 2]);
    assert!(snrs[0] > 45.0);
}

#[test]
fn a_bad_network_stays_continuous() {
    for (mode, drift_ppm) in
        [(BufferMode::Low, 0.0), (BufferMode::Balanced, 200.0), (BufferMode::Stable, -200.0)]
    {
        let mut random = Random(42);
        let network = move |_| {
            // Up to 30 ms of jitter (reordering up to three frames), 2 % loss.
            let delay = 3.0 + random.next().powi(3) * 30.0;
            (random.next() > 0.02).then_some(delay)
        };
        let out =
            Simulation { mode, seconds: 60.0, drift_ppm, network: Box::new(network), ..Default::default() }
                .run();
        let settled = &out.audio[480_000..];
        let snrs = window_snrs(settled, TONE);
        let stats = out.playout.stats();
        let (p10, median) = (snrs[snrs.len() / 10], snrs[snrs.len() / 2]);
        println!("{mode:?}: p10 {p10:.1} dB, median {median:.1} dB, {stats:?}");
        // The tone itself moves 0.066 per sample.
        assert!(largest_step(settled) < 0.08, "{mode:?}: click of {}", largest_step(settled));
        assert!(median > 40.0 && p10 > 20.0);
        assert!(stats.loss_pct < 4.0);
    }
}

#[test]
fn a_terrible_network_never_clicks() {
    let voice = |i: usize| (0.4 * (TAU * 220.0 * i as f64 / 48_000.0).sin()) as f32;
    for seed in 1..=12 {
        let mut random = Random(seed * 7919);
        let mut stall = 0.0_f64;
        let network = move |_| {
            // Frequent stalls of up to 250 ms that empty in a rush.
            stall = if random.next() < 0.01 { random.next() * 250.0 } else { (stall - 10.0).max(0.0) };
            (random.next() > 0.05).then(|| 3.0 + stall + random.next() * 12.0)
        };
        let out = Simulation {
            seconds: 60.0,
            network: Box::new(network),
            source: Box::new(voice),
            ..Default::default()
        }
        .run();
        let step = largest_step(&out.audio);
        println!("seed {seed}: largest step {step:.3}, {:?}", out.playout.stats());
        // The tone moves 0.0115 per sample.
        assert!(step < 0.035, "seed {seed}: {step}");
    }
}

#[test]
fn a_stall_does_not_leave_delay_behind() {
    // Everything sent between 5.0 and 5.4 s arrives together.
    let network = |frame: u32| {
        Some(if (500..540).contains(&frame) { f64::from(540 - frame) * 10.0 + 3.0 } else { 3.0 })
    };
    let out = Simulation { seconds: 40.0, network: Box::new(network), ..Default::default() }.run();
    println!("stall: {:?}", out.buffered);
    assert!(largest_step(&out.audio) < 0.08);
    assert!((out.buffered[39] - 40.0).abs() < 10.0);
    assert!(out.buffered[6..].iter().all(|b| *b < 110.0));
    let snrs = window_snrs(&out.audio[6 * 48_000..], TONE);
    assert!(snrs[0] > 40.0, "{}", snrs[0]);
}

#[test]
fn a_device_that_starts_with_a_gulp_gets_its_delay_back() {
    // The device takes 40 ms at once, a second after the stream began.
    let out = Simulation { gulps: vec![1.0], seconds: 10.0, ..Default::default() }.run();
    println!("gulp: {:?}", out.buffered);
    assert!((out.buffered[2] - 40.0).abs() < 5.0, "{:?}", out.buffered);
    assert!(largest_step(&out.audio) < 0.08);
}

#[test]
fn hiccups_of_the_computer_on_a_bad_network_never_click() {
    let mut worst = 0.0_f32;
    for seed in 1..=15 {
        let mut random = Random(seed * 104_729);
        let gulps = (0..60).map(|i| f64::from(i) + random.next()).collect();
        // Losses come in bursts, as they do on a real Wi-Fi network.
        let mut losing = false;
        let network = move |_| {
            losing = random.next() < if losing { 0.7 } else { 0.03 };
            let delay = 3.0 + random.next().powi(3) * 40.0;
            (!losing).then_some(delay)
        };
        let source = |i: usize| (0.488 * (TAU * 440.0 * i as f64 / 48_000.0).sin()) as f32;
        let out = Simulation {
            seconds: 60.0,
            gulps,
            network: Box::new(network),
            source: Box::new(source),
            ..Default::default()
        }
        .run();
        let step = largest_step(&out.audio);
        println!("hiccups {seed}: step {step:.3}");
        // The tone moves 0.028 per sample.
        worst = worst.max(step);
    }
    assert!(worst < 0.08, "{worst}");
}

#[test]
fn a_phone_that_reconnects_does_not_click() {
    // The new stream starts at every point of the old one's fade-out.
    for wait in 0..12 {
        let mut playout = Playout::default();
        let mut audio = Vec::new();
        let mut block = [0.0; 24];
        for restart in 0..2 {
            for frame in 0..100_u32 {
                let at = (frame as usize + restart * 37) * FRAME + restart * 29;
                let samples =
                    std::array::from_fn(|i| (0.8 * (TAU * 220.0 * (at + i) as f64 / 48_000.0).sin()) as f32);
                playout.push(frame, false, &samples, 0.0);
                for _ in 0..FRAME / block.len() {
                    playout.render(&mut block, 0.0);
                    audio.extend(block);
                }
            }
            playout.reset();
            for _ in 0..wait {
                playout.render(&mut block, 0.0);
                audio.extend(block);
            }
        }
        // The tone moves 0.023 per sample.
        assert!(largest_step(&audio) < 0.04, "after {wait} blocks: {}", largest_step(&audio));
    }
}

#[test]
fn a_lasting_change_of_delay_is_followed() {
    let network = |frame: u32| Some(if frame < 500 { 3.0 } else { 90.0 });
    let out = Simulation { seconds: 20.0, network: Box::new(network), ..Default::default() }.run();
    println!("step: {:?} {:?}", out.buffered, out.playout.stats());
    assert_eq!(out.playout.stats().loss_pct, 0.0);
    assert!(largest_step(&out.audio) < 0.08);
    let snrs = window_snrs(&out.audio[7 * 48_000..], TONE);
    assert!(snrs[0] > 40.0);
}

#[test]
fn muting_is_silent_and_not_counted_as_loss() {
    let out = Simulation { seconds: 30.0, muted: 500..2000, ..Default::default() }.run();
    assert_eq!(out.playout.stats().loss_pct, 0.0);
    let quiet = &out.audio[6 * 48_000..19 * 48_000];
    assert!(quiet.iter().all(|s| *s == 0.0));
    let snrs = window_snrs(&out.audio[21 * 48_000..], TONE);
    assert!(snrs[0] > 60.0);
}

#[test]
fn strange_sequences_do_not_break_it() {
    let mut playout = Playout::default();
    let samples = [0.25; FRAME];
    let mut random = Random(7);
    let mut block = [0.0; FRAME];
    for i in 0..20_000_u32 {
        let seq = match i % 5 {
            0 => (random.next() * f64::from(u32::MAX)) as u32,
            1 => u32::MAX - i % 7,
            _ => i,
        };
        playout.push(seq, random.next() < 0.1, &samples, random.next() * 3000.0 - 500.0);
        playout.render(&mut block, random.next() * 2000.0);
        assert!(block.iter().all(|s| s.abs() < 1.0));
        if i % 1000 == 0 {
            playout.reset();
        }
    }
}
