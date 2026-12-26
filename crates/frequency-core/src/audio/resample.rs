//! Windowed-sinc interpolation at any fractional position.
//!
//! 64 taps with a Kaiser window: flat to about 21.5 kHz at 48 kHz with images
//! below -90 dB. At whole positions and full bandwidth the kernel is a single
//! 1, so audio that needs no correction passes through bit for bit.

pub const TAPS: usize = 64;
/// Samples needed before and after the read position.
pub const HALF: usize = TAPS / 2;
const PHASES: usize = 512;
const KAISER_BETA: f64 = 9.0;

pub struct Kernel {
    /// `PHASES + 1` rows of `TAPS` coefficients.
    table: Vec<[f32; TAPS]>,
}

impl Kernel {
    /// `cutoff` is relative to the input's Nyquist frequency.
    pub fn new(cutoff: f64) -> Self {
        let i0 = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..40 {
                term *= (x / 2.0 / f64::from(k)).powi(2);
                sum += term;
            }
            sum
        };
        let table = (0..=PHASES)
            .map(|phase| {
                let fraction = phase as f64 / PHASES as f64;
                let mut row = [0.0; TAPS];
                for (tap, value) in row.iter_mut().enumerate() {
                    // Tap HALF - 1 sits on the sample just before the position.
                    let x = tap as f64 - (HALF as f64 - 1.0) - fraction;
                    let edge = x / HALF as f64;
                    let window = if edge.abs() >= 1.0 {
                        0.0
                    } else {
                        i0(KAISER_BETA * (1.0 - edge * edge).sqrt()) / i0(KAISER_BETA)
                    };
                    let angle = std::f64::consts::PI * x * cutoff;
                    let sinc = if x == 0.0 { 1.0 } else { angle.sin() / angle };
                    *value = cutoff * sinc * window;
                }
                // Unity gain at DC for every phase.
                let sum: f64 = row.iter().sum();
                let mut out = row.map(|v| (v / sum) as f32);
                if cutoff == 1.0 && (phase == 0 || phase == PHASES) {
                    out = [0.0; TAPS];
                    out[HALF - 1 + phase / PHASES] = 1.0;
                }
                out
            })
            .collect();
        Self { table }
    }

    /// Value at `fraction` (0..1) between `window[HALF - 1]` and `window[HALF]`.
    #[inline]
    pub fn interpolate(&self, window: &[f32; TAPS], fraction: f64) -> f32 {
        let phase = fraction * PHASES as f64;
        let index = (phase as usize).min(PHASES - 1);
        let blend = (phase - index as f64) as f32;
        let (a, b) = (&self.table[index], &self.table[index + 1]);
        // Eight running sums let the compiler use SIMD.
        let mut sums = [0.0_f32; 8];
        for lane in 0..TAPS / 8 {
            for (i, sum) in sums.iter_mut().enumerate() {
                let k = lane * 8 + i;
                *sum += window[k] * (a[k] + (b[k] - a[k]) * blend);
            }
        }
        sums.iter().sum()
    }
}

/// Converts the stream to the device's sample rate, when it is not 48 kHz.
pub struct RateConverter {
    kernel: Kernel,
    step: f64,
    /// Read position inside `history`.
    position: f64,
    history: Vec<f32>,
}

impl RateConverter {
    /// `None` when no conversion is needed.
    pub fn new(from: u32, to: u32) -> Option<Self> {
        if from == to {
            return None;
        }
        // Below Nyquist by the width of the transition band when downsampling.
        let cutoff = if to < from { f64::from(to) / f64::from(from) * 0.96 } else { 1.0 };
        Some(Self {
            kernel: Kernel::new(cutoff),
            step: f64::from(from) / f64::from(to),
            position: (HALF - 1) as f64,
            history: vec![0.0; TAPS],
        })
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.history.extend_from_slice(input);
        loop {
            let base = self.position as usize;
            let start = base + 1 - HALF;
            let Some(window) = self.history.get(start..start + TAPS) else { break };
            let window = window.try_into().expect("slice of TAPS samples");
            out.push(self.kernel.interpolate(window, self.position - base as f64));
            self.position += self.step;
        }
        let used = (self.position as usize + 1 - HALF).min(self.history.len());
        self.history.drain(..used);
        self.position -= used as f64;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Signal to noise and distortion of a tone near `frequency`, in dB. The
    /// exact frequency is searched, since clock correction shifts it slightly.
    pub fn tone_snr(samples: &[f32], frequency: f64, rate: f64) -> f64 {
        let residual = |f: f64| {
            let w = std::f64::consts::TAU * f / rate;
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
        let mut step = frequency * 2e-3;
        while step > frequency * 1e-8 {
            for f in [best.0 - step, best.0 + step] {
                let r = residual(f);
                if r.0 < best.1.0 {
                    best = (f, r);
                }
            }
            step *= 0.7;
        }
        10.0 * (best.1.1 / best.1.0).log10()
    }

    fn tone(frequency: f64, rate: f64, len: usize) -> Vec<f32> {
        (0..len).map(|i| (0.5 * (std::f64::consts::TAU * frequency * i as f64 / rate).sin()) as f32).collect()
    }

    #[test]
    fn whole_positions_are_bit_exact() {
        let kernel = Kernel::new(1.0);
        let window: [f32; TAPS] = std::array::from_fn(|i| (i as f32 * 1.7).sin());
        assert_eq!(kernel.interpolate(&window, 0.0), window[HALF - 1]);
    }

    #[test]
    fn small_corrections_keep_the_highs() {
        // 300 ppm, the worst case of two bad crystals.
        let kernel = Kernel::new(1.0);
        for (frequency, wanted) in
            [(100.0, 90.0), (1000.0, 90.0), (10_000.0, 85.0), (18_000.0, 80.0), (20_000.0, 70.0)]
        {
            let input = tone(frequency, 48_000.0, 6000);
            let mut position = 100.0;
            let out: Vec<f32> = (0..4800)
                .map(|_| {
                    let base = position as usize;
                    let window = input[base + 1 - HALF..][..TAPS].try_into().unwrap();
                    let y = kernel.interpolate(window, position - base as f64);
                    position += 1.0003;
                    y
                })
                .collect();
            let snr = tone_snr(&out, frequency, 48_000.0);
            println!("{frequency} Hz: {snr:.1} dB");
            assert!(snr > wanted, "{frequency} Hz: {snr:.1} dB");
        }
    }

    #[test]
    fn rate_conversion_is_clean() {
        for to in [44_100, 96_000, 16_000] {
            let frequency = 3000.0;
            let mut converter = RateConverter::new(48_000, to).unwrap();
            let mut out = Vec::new();
            for block in tone(frequency, 48_000.0, 24_000).chunks(480) {
                converter.process(block, &mut out);
            }
            assert!(out.len().abs_diff(to as usize / 2) < 40, "{to}: {}", out.len());
            let snr = tone_snr(&out[500..], frequency, f64::from(to));
            println!("to {to}: {snr:.1} dB");
            assert!(snr > 80.0, "{to}: {snr:.1} dB");
        }
        assert!(RateConverter::new(48_000, 48_000).is_none());
    }
}
