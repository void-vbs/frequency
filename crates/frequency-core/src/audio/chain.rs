//! Noise suppression, voice changer, volume, limiter and level meter.

#[cfg(feature = "deep")]
use super::deep::Deep;
use super::from_db;
use super::polish::Polish;
use super::voice::{Voice, VoiceSettings};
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
    polish: Polish,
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
            polish: Polish::default(),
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

    /// The better noise filter, once it is loaded.
    #[cfg(feature = "deep")]
    pub fn set_deep(&mut self, deep: Box<Deep>) {
        self.denoiser.deep = Some(deep);
    }

    pub fn set_studio(&mut self, on: bool) {
        self.polish.set(on);
    }

    pub fn set_voice(&mut self, settings: VoiceSettings) {
        self.voice.set(settings);
    }

    /// Milliseconds that the noise suppression and the voice add.
    pub fn delay_ms(&self) -> f32 {
        (self.denoiser.delay() + self.voice.delay()) as f32 * 1000.0 / SAMPLE_RATE as f32
    }

    pub fn block_size(&self) -> usize {
        if self.denoiser.idle() { SHORT_BLOCK } else { FRAME }
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        self.denoiser.process(samples);
        self.polish.process(samples);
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

/// Takes out the noise, with a crossfade when switching so that it never clicks.
#[derive(Default)]
struct Denoiser {
    wanted: bool,
    /// At work now.
    filter: Option<Filter>,
    /// The better filter, waiting for its turn.
    #[cfg(feature = "deep")]
    deep: Option<Box<Deep>>,
    /// Frames since it was switched on; the first ones are not usable.
    warm: u32,
    mix: f32,
}

enum Filter {
    /// RNNoise, for phones, slow PCs and while the other one loads.
    Small(Box<DenoiseState<'static>>),
    #[cfg(feature = "deep")]
    Deep(Box<Deep>),
}

impl Denoiser {
    const WARM_UP: u32 = 8;

    fn idle(&self) -> bool {
        !self.wanted && self.filter.is_none()
    }

    /// Samples it adds.
    fn delay(&self) -> usize {
        match self.filter {
            None => 0,
            Some(Filter::Small(_)) => 576,
            #[cfg(feature = "deep")]
            Some(Filter::Deep(_)) => Deep::DELAY,
        }
    }

    #[cfg(feature = "deep")]
    fn choose(&mut self) -> Filter {
        self.deep.take().map_or_else(|| Filter::Small(DenoiseState::new()), Filter::Deep)
    }

    #[cfg(not(feature = "deep"))]
    fn choose(&mut self) -> Filter {
        Filter::Small(DenoiseState::new())
    }

    /// Whether the filter at work has to give way to the other one.
    fn outdated(&self) -> bool {
        match &self.filter {
            #[cfg(feature = "deep")]
            Some(Filter::Small(_)) => self.deep.is_some(),
            #[cfg(feature = "deep")]
            Some(Filter::Deep(deep)) => deep.too_slow(),
            _ => false,
        }
    }

    fn process(&mut self, samples: &mut [f32]) {
        if self.idle() {
            return;
        }
        // The block size changes a block after the switch.
        let Ok(input) = <&mut [f32; FRAME]>::try_from(samples) else { return };
        if self.filter.is_none() {
            self.filter = Some(self.choose());
        }
        let keep = self.wanted && !self.outdated();
        let mut clean = [0.0; FRAME];
        match &mut self.filter {
            Some(Filter::Small(state)) => {
                state.process_frame(&mut clean, &input.map(|s| s * 32768.0));
                clean = clean.map(|s| s / 32768.0);
            }
            #[cfg(feature = "deep")]
            Some(Filter::Deep(deep)) => clean = deep.process(input),
            None => {}
        }
        self.warm = (self.warm + 1).min(Self::WARM_UP);
        let target = if keep && self.warm == Self::WARM_UP { 1.0 } else { 0.0 };
        for (sample, clean) in input.iter_mut().zip(clean) {
            let step = 1.0 / FRAME as f32;
            self.mix = (self.mix + (target - self.mix).clamp(-step, step)).clamp(0.0, 1.0);
            *sample += (clean - *sample) * self.mix;
        }
        if !keep && self.mix == 0.0 {
            self.warm = 0;
            match self.filter.take() {
                #[cfg(feature = "deep")]
                Some(Filter::Deep(deep)) if !deep.too_slow() => self.deep = Some(deep),
                _ => {}
            }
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

    /// Somebody who is usually quiet stops talking, clicks on "Record a test"
    /// next to the phone, and talks. The click must not grow with the voice.
    #[test]
    fn nothing_pops_before_the_first_words() {
        const SECOND: usize = SAMPLE_RATE as usize;
        const CLICK: usize = 11 * SECOND;
        const WORDS: usize = CLICK + SECOND / 2;
        let voice = |i: usize| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let syllable = (t * 2.5 * std::f32::consts::TAU).sin().max(0.0).sqrt();
            let tone = |n: i32| (t * 140.0 * n as f32 * std::f32::consts::TAU).sin() / n as f32;
            0.03 * syllable * (1..12).map(tone).sum::<f32>()
        };
        // The dull knock of a finger on a laptop, softer than the voice.
        let knock = |i: usize| {
            let t = i as f32 / SAMPLE_RATE as f32;
            0.02 * (-t / 0.015).exp() * (t * 250.0 * std::f32::consts::TAU).sin()
        };
        let (mut x, mut low) = (1_u32, 0.0);
        let input: Vec<f32> = (0..WORDS + 10 * SECOND)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                low += 0.05 * ((x as f32 / u32::MAX as f32 - 0.5) * 0.01 - low);
                let talking = !(8 * SECOND..WORDS).contains(&i);
                low + if talking { voice(i) } else { 0.0 } + if i < CLICK { 0.0 } else { knock(i - CLICK) }
            })
            .collect();
        let look = |sound: &[f32]| {
            let peak = sound.iter().fold(0.0_f32, |a, b| a.max(b.abs()));
            (peak, sound.windows(2).fold(0.0_f32, |a, w| a.max((w[1] - w[0]).abs())))
        };
        for studio in [false, true] {
            for noise in [false, true] {
                for gain in [0.0, 3.0, 5.0, 12.0] {
                    let mut chain = Chain::default();
                    chain.set_gain_db(gain);
                    chain.set_studio(studio);
                    chain.set_noise_suppression(noise);
                    let mut data = input.clone();
                    data.chunks_mut(FRAME).for_each(|b| chain.process(b));
                    let click = look(&data[CLICK..WORDS]);
                    let words = look(&data[WORDS..WORDS + SECOND / 2]);
                    let steady = look(&data[WORDS + 8 * SECOND..]);
                    let case = format!(
                        "studio {studio}, noise {noise}, {gain} dB: click {click:.3?}, first words {words:.3?}, steady {steady:.3?}"
                    );
                    println!("{case}");
                    let most = if studio { 0.16 } else { 0.4 };
                    assert!(click.0 < steady.0 * most && click.1 < steady.1 * most, "{case}");
                    assert!(words.0 < steady.0 * 1.15 && words.1 < steady.1 * 1.15, "{case}");
                }
            }
        }
    }

    /// Clicks like those of a keyboard, which RNNoise lets through.
    #[cfg(feature = "deep")]
    #[test]
    fn the_better_filter_removes_typing_and_comes_in_smoothly() {
        let mut x = 1_u32;
        let mut typing = |len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (x as f32 / u32::MAX as f32 - 0.5) * 0.6 * (-((i % 7200) as f32) / 250.0).exp()
                })
                .collect()
        };
        let peak = |s: &[f32]| s.iter().fold(0.0_f32, |a, b| a.max(b.abs()));
        let mut chain = Chain::default();
        chain.set_noise_suppression(true);
        let mut data = typing(FRAME * 100);
        data.chunks_mut(FRAME).for_each(|b| chain.process(b));
        assert_eq!(chain.delay_ms(), 12.0);
        let (ready, deep) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || Deep::serve(|deep| ready.send(deep).unwrap()));
        chain.set_deep(Box::new(deep.recv().unwrap()));
        let mut data = typing(FRAME * 400);
        data.chunks_mut(FRAME).for_each(|b| chain.process(b));
        assert_eq!(chain.delay_ms(), 30.0);
        println!("typing left: {:.4}", peak(&data[FRAME * 200..]));
        assert!(peak(&data[FRAME * 200..]) < 0.01);
        chain.set_noise_suppression(false);
        let mut data = typing(FRAME * 2);
        data.chunks_mut(FRAME).for_each(|b| chain.process(b));
        assert_eq!((chain.delay_ms(), chain.block_size()), (0.0, SHORT_BLOCK));
        drop(chain);
        server.join().unwrap();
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
