//! From what the network says of each 10 ms to sound at 24 kHz.

use super::math::{exp, multiply_spectrum};
use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Samples of 10 ms.
pub const HOP: usize = 240;
const PULSE: usize = 512;
const LONG: usize = 768;

struct Transform {
    forward: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    time: Vec<f32>,
    spectrum: Vec<Complex32>,
    spare: Vec<Complex32>,
}

impl Transform {
    fn new(planner: &mut RealFftPlanner<f32>, size: usize) -> Self {
        let (forward, back) = (planner.plan_fft_forward(size), planner.plan_fft_inverse(size));
        Self {
            time: forward.make_input_vec(),
            spectrum: forward.make_output_vec(),
            spare: vec![Complex32::default(); forward.get_scratch_len().max(back.get_scratch_len())],
            forward,
            back,
        }
    }

    // These only fail when a length is wrong, and all are made above.
    fn forward(&mut self) {
        let _ = self.forward.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.spare);
    }

    fn back(&mut self) {
        for i in [0, self.spectrum.len() - 1] {
            self.spectrum[i].im = 0.0;
        }
        let _ = self.back.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.spare);
        let scale = 1.0 / self.time.len() as f32;
        self.time.iter_mut().for_each(|x| *x *= scale);
    }
}

pub struct Synth {
    pulse: Transform,
    noise: Transform,
    long: Transform,
    hann: Vec<f32>,
    /// Between 0 and 1, from one opening of the vocal cords to the next.
    phase: f32,
    random: u32,
    excitation: [f32; HOP * 2],
    raw: [f32; HOP + PULSE],
    filtered: [f32; LONG],
}

impl Synth {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        Self {
            pulse: Transform::new(&mut planner, PULSE),
            noise: Transform::new(&mut planner, HOP * 2),
            long: Transform::new(&mut planner, LONG),
            hann: (0..HOP * 2).map(|i| 0.5 - 0.5 * (TAU * i as f32 / (HOP * 2) as f32).cos()).collect(),
            phase: 0.0,
            random: 1,
            excitation: [0.0; HOP * 2],
            raw: [0.0; HOP + PULSE],
            filtered: [0.0; LONG],
        }
    }

    pub fn reset(&mut self) {
        self.raw.fill(0.0);
        self.filtered.fill(0.0);
    }

    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma,f16c"))]
    pub fn step(
        &mut self,
        pulse: &[f32],
        noise: &[f32],
        filter: &[f32],
        window: &[f32],
        hertz: f32,
        out: &mut [f32],
    ) {
        // The voice itself: a pulse each time the vocal cords open.
        let speed = hertz / 24_000.0;
        for i in 0..HOP {
            let next = self.phase + speed;
            if next < 1.0 {
                self.phase = next;
                continue;
            }
            let fraction = (1.0 - self.phase) / speed;
            self.phase = next - 1.0;
            for (k, bin) in self.pulse.spectrum.iter_mut().enumerate() {
                let turn = if k == 0 || k == PULSE / 2 { 0.0 } else { pulse[PULSE / 2 + k] };
                let half_turn = if k % 2 == 1 { PI } else { 0.0 };
                let angle = turn + half_turn - k as f32 * TAU / PULSE as f32 * fraction;
                *bin = Complex32::from_polar(exp(pulse[k]), angle);
            }
            self.pulse.back();
            for ((x, p), w) in self.raw[i..].iter_mut().zip(&self.pulse.time).zip(window) {
                *x += p * w;
            }
        }

        // Breath and consonants.
        self.excitation.copy_within(HOP.., 0);
        for x in &mut self.excitation[HOP..] {
            self.random ^= self.random << 13;
            self.random ^= self.random >> 17;
            self.random ^= self.random << 5;
            *x = self.random as f32 / u32::MAX as f32 - 0.5;
        }
        self.noise.time.copy_from_slice(&self.excitation);
        self.noise.forward();
        self.noise.spectrum[0] = Complex32::default();
        for (bin, level) in self.noise.spectrum[1..].iter_mut().zip(noise) {
            *bin *= *level;
        }
        self.noise.back();
        for ((x, n), w) in self.raw.iter_mut().zip(&self.noise.time).zip(&self.hann) {
            *x += n * w;
        }

        // A last touch over both.
        self.long.time[..PULSE].copy_from_slice(filter);
        self.long.time[0] += 1.0;
        self.long.time[PULSE..].fill(0.0);
        self.long.forward();
        let mut touch = [Complex32::default(); LONG / 2 + 1];
        touch.copy_from_slice(&self.long.spectrum);
        self.long.time[..HOP].copy_from_slice(&self.raw[..HOP]);
        self.long.time[HOP..].fill(0.0);
        self.long.forward();
        multiply_spectrum(&mut self.long.spectrum, &touch);
        self.long.back();
        for (x, y) in self.filtered.iter_mut().zip(&self.long.time) {
            *x += y;
        }

        out.copy_from_slice(&self.filtered[..HOP]);
        self.filtered.copy_within(HOP.., 0);
        self.filtered[LONG - HOP..].fill(0.0);
        self.raw.copy_within(HOP.., 0);
        self.raw[PULSE..].fill(0.0);
    }
}
