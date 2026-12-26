//! Voices made by a neural network, Beatrice 2 (MIT), without a graphics card.
//!
//! One network listens to what is said and another to the pitch, and a third
//! says the same with another voice. The voices are blends of several speakers,
//! so they belong to nobody. Every step takes 10 ms of sound at 16 kHz.

mod math;
mod model;
mod net;
mod synth;

pub use math::supported;
pub use model::ModelError;

use super::Preset;
use super::shift::Center;
use math::{gelu, silu};
use model::{Linear, Model as Networks};
use net::StackState;
use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Instant;
use synth::{HOP, Synth};

/// Samples at 16 kHz of a step, and those each network hears.
const STEP: usize = 160;
const EARS: usize = 240;
const HEARD: usize = 560;
/// Longest period of the voice that is looked for, and samples compared.
const LAGS: usize = 256;
const COMPARED: usize = 304;
const BINS: usize = 448;
const BINS_PER_OCTAVE: f32 = 96.0;
/// Octaves of the lowest pitch, 55 Hz.
const LOWEST: f32 = 5.781_36;
/// Taps of the filters that change the sample rate.
const DOWN: usize = 97;
const UP: usize = 65;
/// Samples at 48 kHz from what goes in to what comes out: one step to fill it,
/// 27.5 ms that the networks look ahead, and the two filters.
pub const DELAY: usize = 480 + 1320 + (DOWN + UP) / 2 - 1;
/// Level of speech, in dB, that the networks understand best.
const LEVEL: f32 = -20.0;
/// Part of the time that a step may take on average, to leave the processor
/// something for games.
const TOO_SLOW: f32 = 0.5;

/// How each voice uses the network.
#[derive(Clone, Copy)]
struct Design {
    preset: Preset,
    /// Its name in the file.
    name: &'static str,
    /// Usual pitch, in hertz.
    target: f32,
    melody: f32,
    formant: f32,
}

const DESIGNS: [Design; 4] = [
    Design { preset: Preset::AiGirl, name: "ai_girl", target: 210.0, melody: 1.1, formant: 0.0 },
    Design { preset: Preset::AiAnime, name: "ai_anime", target: 300.0, melody: 1.25, formant: 1.5 },
    Design { preset: Preset::AiBoy, name: "ai_boy", target: 140.0, melody: 1.0, formant: 0.0 },
    Design { preset: Preset::AiNarrator, name: "ai_narrator", target: 95.0, melody: 1.0, formant: -0.5 },
];

/// The networks with their memory, ready to convert. It is big, and creating it
/// takes a moment, so that is done away from the audio.
pub struct Neural {
    networks: Networks,
    pub phone: StackState,
    pub pitch: StackState,
    pub mix: StackState,
    pub pulse: StackState,
    pub noise: StackState,
    pub filter: StackState,
    fft: Arc<dyn RealToComplex<f32>>,
    fft_time: Vec<f32>,
    fft_spare: Vec<Complex32>,
    spectrum: Vec<Complex32>,
    before: Vec<Complex32>,
    window: Vec<f32>,
    synth: Synth,

    voice: usize,
    /// Semitones asked for by the person.
    pitch_shift: f32,
    formant_shift: f32,
    center: Center,

    down: Vec<f32>,
    up: Vec<f32>,
    /// Last input at 48 kHz, twice over so that it reads in one go.
    recent: [f32; DOWN * 2],
    at: usize,
    count: usize,
    heard: [f32; HEARD],
    filled: usize,
    /// Last output at 24 kHz.
    made: [f32; HOP + UP / 2],
    /// Brings a quiet microphone to that level. The sound that comes out goes
    /// back to the level of the person.
    gain: f32,
    back: f32,
    speech: f32,
    voiced: u32,
    gate: f32,
    open: f32,
    load: f32,
    steps: u32,
}

/// What the network heard in one step.
#[derive(Default, Clone, Copy)]
struct Tune {
    /// 0 to 447, in steps of an eighth of a semitone from 55 Hz.
    bin: usize,
    /// What the network was trained with: not voiced, half and double pitch.
    doubts: [f32; 3],
    /// How likely the pitch is. Low without voice.
    sure: f32,
}

fn low_pass(taps: usize, hertz: f32, gain: f32) -> Vec<f32> {
    let middle = (taps / 2) as f32;
    let mut filter: Vec<f32> = (0..taps)
        .map(|i| {
            let x = i as f32 - middle;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (2.0 * PI * hertz / 48_000.0 * x).sin() / (2.0 * PI * hertz / 48_000.0 * x)
            };
            let w = PI * x / (middle + 1.0);
            sinc * (0.42 + 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
        })
        .collect();
    let sum: f32 = filter.iter().sum();
    filter.iter_mut().for_each(|t| *t *= gain / sum);
    filter
}

impl Neural {
    pub fn parse(bytes: &[u8]) -> Result<Self, ModelError> {
        let networks = Networks::parse(bytes, &DESIGNS.map(|d| d.name))?;
        let fft = RealFftPlanner::new().plan_fft_forward(HEARD);
        let bins = || vec![Complex32::default(); HEARD / 2 + 1];
        Ok(Self {
            phone: StackState::new(&networks.phone),
            pitch: StackState::new(&networks.pitch),
            mix: StackState::new(&networks.mix),
            pulse: StackState::new(&networks.pulse.0),
            noise: StackState::new(&networks.noise.0),
            filter: StackState::new(&networks.filter.0),
            fft_time: vec![0.0; HEARD],
            fft_spare: fft.make_scratch_vec(),
            fft,
            spectrum: bins(),
            before: bins(),
            window: (0..HEARD).map(|i| (PI * (i as f32 + 0.5) / HEARD as f32).sin()).collect(),
            synth: Synth::new(),
            voice: 0,
            pitch_shift: 0.0,
            formant_shift: 0.0,
            center: Center::default(),
            down: low_pass(DOWN, 7600.0, 1.0),
            up: low_pass(UP, 11_400.0, 2.0),
            recent: [0.0; DOWN * 2],
            at: 0,
            count: 0,
            heard: [0.0; HEARD],
            filled: 0,
            made: [0.0; HOP + UP / 2],
            gain: 1.0,
            back: 1.0,
            speech: LEVEL,
            voiced: 0,
            gate: 0.0,
            open: 0.0,
            load: 0.0,
            steps: 0,
            networks,
        })
    }

    /// Changing between its voices needs no more than this.
    pub fn set(&mut self, settings: &super::VoiceSettings) {
        if let Some(voice) = DESIGNS.iter().position(|d| d.preset == settings.preset) {
            self.voice = voice;
        }
        self.pitch_shift = settings.pitch;
        // The network only knows two semitones each way.
        self.formant_shift = settings.formant / 3.0;
    }

    /// Forgets what it heard.
    pub fn reset(&mut self) {
        for state in [
            &mut self.phone,
            &mut self.pitch,
            &mut self.mix,
            &mut self.pulse,
            &mut self.noise,
            &mut self.filter,
        ] {
            state.reset();
        }
        self.synth.reset();
        self.center = Center::default();
        self.recent.fill(0.0);
        self.heard.fill(0.0);
        self.made.fill(0.0);
        self.before.fill(Complex32::default());
        (self.at, self.count, self.filled) = (0, 0, 0);
        (self.gain, self.back, self.speech, self.voiced) = (1.0, 1.0, LEVEL, 0);
        (self.gate, self.open, self.load, self.steps) = (0.0, 0.0, 0.0, 0);
    }

    /// Whether this PC cannot keep up with it.
    pub fn too_slow(&self) -> bool {
        self.steps > 50 && self.load > TOO_SLOW
    }

    /// Part of one core in use.
    pub fn load(&self) -> f32 {
        self.load
    }

    pub fn process(&mut self, input: f32) -> f32 {
        self.recent[self.at] = input;
        self.recent[self.at + DOWN] = input;
        self.at = (self.at + 1) % DOWN;
        if self.count % 3 == 2 {
            let sample: f32 =
                self.recent[self.at..self.at + DOWN].iter().zip(&self.down).map(|(x, t)| x * t).sum();
            self.heard[HEARD - STEP + self.filled] = sample * self.gain;
            self.filled += 1;
        }
        self.count += 1;
        if self.filled == STEP {
            self.count = 0;
            self.filled = 0;
            let start = Instant::now();
            self.turn();
            // One long pause is the system's doing, and says nothing of the rest.
            let load = (start.elapsed().as_secs_f32() / 0.01).min(1.0);
            self.load += (load - self.load) * if self.steps == 0 { 1.0 } else { 0.02 };
            self.steps += 1;
            self.heard.copy_within(STEP.., 0);
        }
        // `made` holds the last filter's worth of the step before, and this one.
        let half = self.count;
        let first = half / 2 + half % 2;
        let out: f32 =
            self.up[half % 2..].iter().step_by(2).zip(&self.made[first..]).map(|(t, x)| t * x).sum();
        self.gate += (self.open - self.gate) * 0.002;
        self.back += (1.0 / self.gain - self.back) * 0.002;
        (out * self.gate * self.back).clamp(-4.0, 4.0)
    }

    /// Converts the 10 ms that were just completed.
    #[allow(unused_unsafe)]
    fn turn(&mut self) {
        // Below what a phone picks up in a quiet room there is only noise, and
        // the network would try to say something with it.
        let power = self.heard.iter().map(|x| x * x).sum::<f32>() / HEARD as f32;
        let level = 10.0 * (power / (self.gain * self.gain) + 1e-12).log10();
        self.open = ((level + 72.0) / 10.0).clamp(0.0, 1.0);
        self.made.copy_within(HOP.., 0);
        let mut new = [0.0; HOP];
        // SAFETY: parsing the networks checks the processor.
        unsafe {
            let (phone, energy, tune) = self.listen();
            let design = DESIGNS[self.voice];
            let mut hertz = tune.octave();
            if tune.sure > 0.7 && self.open > 0.5 {
                self.center.add(hertz);
                self.voiced += 1;
                self.speech += (level - self.speech) * (1.0 / self.voiced as f32).max(0.01);
                self.gain = super::super::from_db((LEVEL - self.speech).clamp(-12.0, 30.0));
            }
            let usual = if self.center.total > 0.0 { self.center.octave } else { hertz };
            hertz = design.target.log2() + (hertz - usual) * design.melody + self.pitch_shift / 12.0;
            let bin = ((hertz - LOWEST) * BINS_PER_OCTAVE).round().clamp(1.0, BINS as f32 - 1.0) as usize;
            self.speak(&phone, energy, tune.doubts, bin, design.formant + self.formant_shift, &mut new);
        }
        // Whatever happens, no damaged sound goes on.
        for (out, x) in self.made[UP / 2..].iter_mut().zip(new) {
            *out = if x.is_finite() { x.clamp(-2.0, 2.0) } else { 0.0 };
        }
    }

    /// What is said now, its strength and, 20 ms late, its pitch.
    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    fn listen(&mut self) -> ([f32; 128], f32, Tune) {
        let net = &self.networks;
        // Convolutions shrink 240 samples to a single step.
        let mut a = [0.0_f32; 47 * 16];
        let mut b = [0.0_f32; 47 * 16];
        a[..EARS].copy_from_slice(&self.heard[HEARD - EARS..]);
        let (mut channels, mut length) = (1, EARS);
        for (layer, stride) in net.ears.iter().zip([5, 2, 2, 2, 2, 2]) {
            length = (length - layer.inputs / channels) / stride + 1;
            for (i, out) in b[..length * layer.outputs].chunks_exact_mut(layer.outputs).enumerate() {
                let from = i * stride * channels;
                layer.apply(&a[from..from + layer.inputs], out);
            }
            channels = layer.outputs;
            gelu(&mut b[..length * channels]);
            std::mem::swap(&mut a, &mut b);
        }
        let mut x = [0.0; 128];
        net.ears_norm.apply(&a[..128], &mut x);
        let mut y = [0.0; 128];
        net.phone.step(&mut self.phone, &x, None, &mut y);
        gelu(&mut y);
        net.phone_head.apply(&y, &mut x);

        // Spectrum, how its phases turn, and how it resembles itself later.
        std::mem::swap(&mut self.spectrum, &mut self.before);
        self.fft_time.copy_from_slice(&self.heard);
        // It only fails when a length is wrong.
        let _ = self.fft.process_with_scratch(&mut self.fft_time, &mut self.spectrum, &mut self.fft_spare);
        let mut features = [0.0; 192];
        for i in 0..64 {
            let now = self.spectrum[i];
            features[i] = (now.norm() + 1e-5).log10();
            let turn = now * self.before[i].conj();
            let turn = turn / (turn.norm() + 1e-5);
            features[64 + i] = turn.re;
            features[128 + i] = turn.im;
        }
        let mut difference = [0.0; LAGS];
        let last = &self.heard[HEARD - COMPARED..];
        for (i, d) in difference.iter_mut().enumerate() {
            let before = &self.heard[LAGS - 1 - i..LAGS - 1 - i + COMPARED];
            let mut sums = [0.0_f32; 8];
            for (x, y) in last.as_chunks::<8>().0.iter().zip(before.as_chunks::<8>().0) {
                for k in 0..8 {
                    sums[k] += (x[k] - y[k]) * (x[k] - y[k]);
                }
            }
            *d = (sums.iter().sum::<f32>() * 2.0 / COMPARED as f32).sqrt();
        }
        let power: f32 = self.heard.iter().zip(&self.window).map(|(x, w)| (x * w) * (x * w)).sum();
        let energy = power.max(1e-3).log10() * 0.5;

        let mut x192 = [0.0; 192];
        let mut sum = [0.0; 192];
        for (layers, input) in [(&net.spectrum, &features[..]), (&net.correlation, &difference[..])] {
            let mut inner = [0.0; 192];
            layers[0].apply(input, &mut inner);
            gelu(&mut inner);
            layers[1].apply(&inner, &mut x192);
            for (s, x) in sum.iter_mut().zip(&x192) {
                *s += x;
            }
        }
        gelu(&mut sum);
        net.pitch.step(&mut self.pitch, &sum, None, &mut x192);
        let mut chances = [0.0; BINS];
        net.pitch_head.apply(&x192, &mut chances);
        math::softmax(&mut chances);
        (x, energy, Tune::from(&chances))
    }

    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    fn speak(
        &mut self,
        phone: &[f32],
        energy: f32,
        doubts: [f32; 3],
        bin: usize,
        formant: f32,
        out: &mut [f32; HOP],
    ) {
        let net = &self.networks;
        let speaker = &net.speakers[self.voice];
        let scale = 1.0 / (math::dot(phone, phone) / phone.len() as f32 + 1.19e-7).sqrt();
        let mut normal = [0.0; 128];
        math::add_scaled(&mut normal, scale, phone);
        let mut x = [0.0; 256];
        let mut y = [0.0; 256];
        net.embed_phone.apply(&normal, &mut x);
        net.embed_features.apply(&[energy, doubts[0], doubts[1], doubts[2]], &mut y);
        math::add_scaled(&mut x, 1.0, &y);
        math::add_scaled(&mut x, 1.0, &net.embed_pitch[bin * 256..(bin + 1) * 256]);
        math::add_scaled(&mut x, 1.0, &speaker.embedding);
        // One row for each half semitone from -2 to 2.
        let row = (formant.clamp(-2.0, 2.0) + 2.0) * 2.0;
        let (low, mix) = ((row as usize).min(7), row - (row as usize).min(7) as f32);
        math::add_scaled(&mut x, 1.0 - mix, &net.embed_formant[low * 256..(low + 1) * 256]);
        math::add_scaled(&mut x, mix, &net.embed_formant[(low + 1) * 256..(low + 2) * 256]);
        silu(&mut x);
        self.vocode(&x, bin, out);
    }

    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    fn vocode(&mut self, x: &[f32], bin: usize, out: &mut [f32; HOP]) {
        let [pulse, noise, filter] = &self.shape(x);
        let hertz = 55.0 * (bin as f32 / BINS_PER_OCTAVE).exp2();
        self.synth.step(pulse, &noise[..HOP], filter, &self.networks.window, hertz, out);
    }

    /// Pulse, noise and filter of the voice.
    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    fn shape(&mut self, x: &[f32]) -> [[f32; 512]; 3] {
        let net = &self.networks;
        let speaker = &net.speakers[self.voice];
        let mut mixed = [0.0; 256];
        net.mix.step(&mut self.mix, x, Some(speaker), &mut mixed);
        let mut shapes = [[0.0; 512]; 3];
        let parts: [(&(model::Stack, Linear), &mut StackState); 3] =
            [(&net.pulse, &mut self.pulse), (&net.noise, &mut self.noise), (&net.filter, &mut self.filter)];
        for (((stack, end), state), out) in parts.into_iter().zip(&mut shapes) {
            let mut y = [0.0; 256];
            stack.step(state, &mixed, None, &mut y);
            silu(&mut y);
            end.apply(&y, &mut out[..end.outputs]);
        }
        shapes
    }
}

impl Tune {
    fn octave(&self) -> f32 {
        LOWEST + self.bin as f32 / BINS_PER_OCTAVE
    }

    fn from(chances: &[f32; BINS]) -> Self {
        // The best four in a row, without the first, which means not voiced.
        const OCTAVE: usize = BINS_PER_OCTAVE as usize;
        let band = |i: usize| chances[i..i + 4].iter().sum::<f32>();
        let (mut best, mut most) = (1, 0.0);
        for i in 1..=BINS - 4 {
            if band(i) > most {
                (best, most) = (i, band(i));
            }
        }
        let bin = (best..best + 4).fold(best, |a, b| if chances[b] > chances[a] { b } else { a });
        let half = if best > OCTAVE { band(best - OCTAVE) } else { 0.0 };
        let double = if best + OCTAVE <= BINS - 4 { band(best + OCTAVE) } else { 0.0 };
        Self { bin, sure: most, doubts: [chances[0], half / (most + 1e-6), double / (most + 1e-6)] }
    }
}

#[cfg(test)]
mod tests;
