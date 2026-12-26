//! The parts of a voice that are not its pitch: filters, saturation, metal and
//! rooms. All of them are silent when the input is.

use crate::SAMPLE_RATE;
use std::f32::consts::{PI, TAU};

const RATE: f32 = SAMPLE_RATE as f32;

/// Stops tails before they reach numbers that are slow to compute with.
fn settle(value: f32) -> f32 {
    if value.abs() < 1e-12 { 0.0 } else { value }
}

/// Second-order filter, from the Audio EQ Cookbook.
#[derive(Clone, Copy)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Self { b: b.map(|v| v / a[0]), a: [a[1] / a[0], a[2] / a[0]], z: [0.0; 2] }
    }

    pub fn low_pass(hertz: f32, q: f32) -> Self {
        let (sin, cos) = (TAU * hertz / RATE).sin_cos();
        let alpha = sin / (2.0 * q);
        let b = (1.0 - cos) / 2.0;
        Self::new([b, 1.0 - cos, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn high_pass(hertz: f32, q: f32) -> Self {
        let (sin, cos) = (TAU * hertz / RATE).sin_cos();
        let alpha = sin / (2.0 * q);
        let b = (1.0 + cos) / 2.0;
        Self::new([b, -1.0 - cos, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn peak(hertz: f32, q: f32, db: f32) -> Self {
        let gain = 10_f32.powf(db / 40.0);
        let (sin, cos) = (TAU * hertz / RATE).sin_cos();
        let alpha = sin / (2.0 * q);
        Self::new(
            [1.0 + alpha * gain, -2.0 * cos, 1.0 - alpha * gain],
            [1.0 + alpha / gain, -2.0 * cos, 1.0 - alpha / gain],
        )
    }

    pub fn low_shelf(hertz: f32, db: f32) -> Self {
        Self::shelf(hertz, db, 1.0)
    }

    pub fn high_shelf(hertz: f32, db: f32) -> Self {
        Self::shelf(hertz, db, -1.0)
    }

    fn shelf(hertz: f32, db: f32, side: f32) -> Self {
        let gain = 10_f32.powf(db / 40.0);
        let (sin, cos) = (TAU * hertz / RATE).sin_cos();
        let slope = 2.0 * gain.sqrt() * sin / 2.0 * 2_f32.sqrt();
        let (plus, minus) = (gain + 1.0, (gain - 1.0) * side);
        Self::new(
            [
                gain * (plus - minus * cos + slope),
                2.0 * gain * (minus - plus * cos),
                gain * (plus - minus * cos - slope),
            ],
            [plus + minus * cos + slope, -2.0 * (minus + plus * cos), plus + minus * cos - slope],
        )
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = settle(self.b[1] * x - self.a[0] * y + self.z[1]);
        self.z[1] = settle(self.b[2] * x - self.a[1] * y);
        y
    }
}

/// Follows the peaks: up at once, down in about 60 ms.
#[derive(Default)]
pub struct Envelope(f32);

impl Envelope {
    pub fn process(&mut self, x: f32) -> f32 {
        self.0 = settle((self.0 * 0.99965).max(x.abs()));
        self.0
    }
}

/// The same distortion whether one whispers or shouts, and never louder.
pub fn saturate(x: f32, envelope: f32, drive: f32) -> f32 {
    if envelope < 1e-7 { x } else { envelope * (drive * x / envelope).tanh() / drive.tanh() }
}

pub struct Noise(u32);

impl Default for Noise {
    fn default() -> Self {
        Self(1)
    }
}

impl Noise {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// Slow or audible sine.
#[derive(Default)]
pub struct Oscillator(f32);

impl Oscillator {
    pub fn next(&mut self, hertz: f32) -> f32 {
        self.0 = (self.0 + hertz / RATE).fract();
        (TAU * self.0).sin()
    }
}

/// A delay whose output is fed back into it, darker each time.
pub struct Loop {
    buffer: Box<[f32]>,
    length: usize,
    at: usize,
    dark: f32,
}

impl Loop {
    pub fn new(longest: usize) -> Self {
        Self { buffer: vec![0.0; longest].into(), length: longest, at: 0, dark: 0.0 }
    }

    pub fn reset(&mut self, length: usize) {
        self.buffer.fill(0.0);
        self.length = length.clamp(1, self.buffer.len());
        self.at = 0;
        self.dark = 0.0;
    }

    /// Returns the sound `length` samples ago.
    pub fn process(&mut self, x: f32, feedback: f32, damping: f32) -> f32 {
        let y = self.buffer[self.at];
        self.dark = settle(y + (self.dark - y) * damping);
        self.buffer[self.at] = settle(x + self.dark * feedback);
        self.at = (self.at + 1) % self.length;
        y
    }

    fn all_pass(&mut self, x: f32) -> f32 {
        let y = self.buffer[self.at];
        self.buffer[self.at] = settle(x + y * 0.5);
        self.at = (self.at + 1) % self.length;
        y - x
    }
}

/// Schroeder and Moorer's room, with the tuning of Jezar's Freeverb (public domain).
pub struct Room {
    combs: [Loop; 8],
    diffusers: [Loop; 4],
}

impl Room {
    pub fn new() -> Self {
        let at_48k = |samples: usize| Loop::new(samples * 480 / 441);
        Self {
            combs: [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617].map(at_48k),
            diffusers: [556, 441, 341, 225].map(at_48k),
        }
    }

    pub fn reset(&mut self) {
        for line in self.combs.iter_mut().chain(&mut self.diffusers) {
            line.reset(usize::MAX);
        }
    }

    pub fn process(&mut self, x: f32, size: f32) -> f32 {
        let mut sum: f32 = self.combs.iter_mut().map(|c| c.process(x, size, 0.3)).sum();
        for diffuser in &mut self.diffusers {
            sum = diffuser.all_pass(sum);
        }
        sum * 0.125
    }
}

/// Fades that keep the loudness steady would overshoot with equal signals, so
/// this one only softens the corners.
pub fn ease(at: f32) -> f32 {
    0.5 - 0.5 * (PI * at.clamp(0.0, 1.0)).cos()
}
