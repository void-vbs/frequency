//! Hides lost packets by continuing the last pitch period of the voice, the
//! same idea as ITU-T G.711 Appendix I, and fading out when a gap lasts.

const RATE: usize = crate::SAMPLE_RATE as usize;
/// 70 Hz to 400 Hz covers speech.
const MIN_LAG: usize = RATE / 400;
const MAX_LAG: usize = RATE / 70;
const MATCH: usize = 480;
/// History the concealer looks at.
pub const HISTORY: usize = MAX_LAG + MATCH + 1;
/// Full level for this long, then a fade to silence.
const HOLD: usize = RATE / 100;
const FADE: usize = RATE / 20;
/// Removes the step where real audio stops and the copy starts.
const SMOOTH: usize = 96;

pub struct Concealer {
    period: Vec<f32>,
    /// Samples made since the last real one.
    made: usize,
    step: f32,
}

impl Concealer {
    /// `history` holds the samples just before the gap.
    pub fn new(history: &[f32; HISTORY]) -> Self {
        let lag = pitch_lag(history);
        let mut period = history[HISTORY - lag..].to_vec();
        // The end leads into the start, so that repeating it has no seam.
        let overlap = lag / 4;
        for i in 0..overlap {
            let blend = (i + 1) as f32 / (overlap + 1) as f32;
            let before_start = history[HISTORY - lag - overlap + i];
            let value = &mut period[lag - overlap + i];
            *value += (before_start - *value) * blend;
        }
        let step = history[HISTORY - 1] - history[HISTORY - 1 - lag];
        Self { period, made: 0, step }
    }

    /// Continues silence, so that whatever comes next fades in.
    pub fn silent() -> Self {
        Self { period: vec![0.0], made: HOLD + FADE, step: 0.0 }
    }

    pub fn next_sample(&mut self) -> f32 {
        let n = self.made;
        self.made += 1;
        if n >= HOLD + FADE {
            return 0.0;
        }
        let mut value = self.period[n % self.period.len()];
        if n < SMOOTH {
            let x = 1.0 - n as f32 / SMOOTH as f32;
            value += self.step * x * x;
        }
        let gain = 1.0 - n.saturating_sub(HOLD) as f32 / FADE as f32;
        value * gain
    }
}

/// Distance at which the end of `history` best repeats itself.
fn pitch_lag(history: &[f32; HISTORY]) -> usize {
    let recent = &history[HISTORY - MATCH..];
    let mut best = (0.0, MAX_LAG);
    for lag in MIN_LAG..=MAX_LAG {
        let past = &history[HISTORY - MATCH - lag..][..MATCH];
        let (mut cross, mut energy) = ([0.0_f32; 8], [0.0_f32; 8]);
        for (r, p) in recent.as_chunks::<8>().0.iter().zip(past.as_chunks::<8>().0) {
            for i in 0..8 {
                cross[i] += r[i] * p[i];
                energy[i] += p[i] * p[i];
            }
        }
        let (cross, energy) = (cross.iter().sum::<f32>(), energy.iter().sum::<f32>());
        if cross > 0.0 {
            let score = cross * cross / (energy + 1e-6);
            // The margin prefers the shortest of equally good multiples.
            if score > best.0 * 1.0001 {
                best = (score, lag);
            }
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continues_a_periodic_sound_then_fades() {
        let voice = |i: usize| {
            let w = std::f32::consts::TAU * 150.0 / RATE as f32 * i as f32;
            0.3 * w.sin() + 0.2 * (3.0 * w).sin()
        };
        let history = std::array::from_fn(voice);
        let mut concealer = Concealer::new(&history);
        for i in 0..HOLD {
            let made = concealer.next_sample();
            assert!((made - voice(HISTORY + i)).abs() < 0.01, "sample {i}");
        }
        for _ in 0..FADE {
            concealer.next_sample();
        }
        assert_eq!(concealer.next_sample(), 0.0);
    }

    #[test]
    fn silence_and_noise_do_not_blow_up() {
        let mut quiet = Concealer::new(&[0.0; HISTORY]);
        assert!((0..5000).all(|_| quiet.next_sample() == 0.0));
        let mut x = 1_u32;
        let noise = std::array::from_fn(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x as f32 / u32::MAX as f32 - 0.5
        });
        let mut concealer = Concealer::new(&noise);
        assert!((0..5000).all(|_| concealer.next_sample().abs() < 1.6));
    }
}
