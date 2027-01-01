#![allow(dead_code)] // Each test program uses its own part.

use std::f64::consts::TAU;

/// Small reproducible random generator (xorshift).
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    pub fn nth(mut self, n: u32) -> f64 {
        (0..n).for_each(|_| _ = self.next());
        self.next()
    }
}

/// Signal against everything else, in dB, for a tone near `frequency`. Clock
/// correction shifts tones a little, so the exact frequency is searched.
pub fn tone_snr(samples: &[f32], frequency: f64) -> f64 {
    let residual = |f: f64| {
        let w = TAU * f / 48_000.0;
        let (mut ss, mut cc, mut sc, mut sx, mut cx, mut xx) = (0., 0., 0., 0., 0., 0.);
        for (i, x) in samples.iter().enumerate() {
            let (s, c) = (w * i as f64).sin_cos();
            let x = f64::from(*x);
            ss += s * s;
            cc += c * c;
            sc += s * c;
            sx += s * x;
            cx += c * x;
            xx += x * x;
        }
        let det = ss * cc - sc * sc;
        let (a, b) = ((sx * cc - cx * sc) / det, (cx * ss - sx * sc) / det);
        let fit = a * sx + b * cx;
        ((xx - fit).max(1e-30), fit)
    };
    let mut best = (frequency, residual(frequency));
    let mut step = frequency * 4e-3;
    while step > frequency * 1e-7 {
        for f in [best.0 - step, best.0 + step] {
            let r = residual(f);
            if r.0 < best.1.0 {
                best = (f, r);
            }
        }
        step *= 0.7;
    }
    10.0 * (best.1.1.max(1e-30) / best.1.0).log10()
}

/// SNR of up to 150 windows of 100 ms spread over the audio, worst first.
pub fn window_snrs(samples: &[f32], frequency: f64) -> Vec<f64> {
    let mut all: Vec<f64> = samples
        .as_chunks::<4800>()
        .0
        .iter()
        .step_by((samples.len() / 4800 / 150).max(1))
        .map(|w| tone_snr(w, frequency))
        .collect();
    all.sort_by(f64::total_cmp);
    all
}

pub fn largest_step(samples: &[f32]) -> f32 {
    samples.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}
