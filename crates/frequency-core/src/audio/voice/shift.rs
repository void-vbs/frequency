//! Pitch and formant shifting for one voice, with TD-PSOLA.
//!
//! The voice is cut into grains, one per vibration of the vocal cords. Putting
//! them closer together or further apart changes the pitch and leaves the
//! timbre alone; playing each one faster or slower moves the formants and
//! leaves the pitch alone. Breath and consonants have no period, so they keep
//! their own timing.

use crate::SAMPLE_RATE;
use std::f32::consts::PI;

/// What the shifter adds to the delay: 25 ms.
pub const DELAY: usize = 1200;

const RING: usize = 8192;
const MASK: i64 = RING as i64 - 1;

/// The pitch is searched at 12 kHz, without what lies above the first formants.
const DECIMATION: usize = 4;
const FIR: usize = 41;
const LOW_RING: usize = 2048;
const LOW_MASK: i64 = LOW_RING as i64 - 1;
const WINDOW: usize = 240;
const MIN_LAG: usize = 20;
const MAX_LAG: usize = 200;
/// A new estimate every 5 ms.
const HOP: i64 = 60;

/// Grains of sound without a pitch, 6 ms apart.
const UNVOICED: f64 = 288.0;

const TAPS: usize = 16;
const PHASES: usize = 512;

const MARKS: usize = 64;

/// How to transform the next grain.
#[derive(Debug, Clone, Copy)]
pub struct Shift {
    /// 2 is an octave up.
    pub pitch: f32,
    /// Above 1 sounds like a smaller head.
    pub formant: f32,
    /// Takes every other grain down, which adds a rough octave below.
    pub growl: f32,
}

/// Centre of one grain in the input.
#[derive(Clone, Copy, Default)]
struct Mark {
    at: f64,
    /// Distance to the marks before and after.
    left: f64,
    right: f64,
    voiced: bool,
}

pub struct Shifter {
    /// Samples received.
    now: i64,
    input: Box<[f32]>,
    output: Box<[f32]>,
    low: Box<[f32]>,
    low_now: i64,
    filter: [f32; FIR],
    /// Sinc interpolation, one row for each fraction of a sample.
    kernel: Box<[[f32; TAPS]]>,
    /// Period in samples, when there is a voice.
    period: Option<f32>,
    marks: [Mark; MARKS],
    made: usize,
    /// Where the centre of the next output grain goes.
    next: f64,
    /// How much longer than the original the last grain was.
    stretch: f64,
    grains: u32,
    center: Center,
}

/// The usual pitch of the speaker: the median of what was heard, which a few
/// wrong estimates or a creaky ending do not move.
pub struct Center {
    /// Time spent at each pitch, 32 steps an octave from 55 Hz up.
    heard: [f32; 128],
    pub total: f32,
    pub octave: f32,
}

impl Default for Center {
    fn default() -> Self {
        Self { heard: [0.0; 128], total: 0.0, octave: 0.0 }
    }
}

impl Center {
    const LOWEST: f32 = 5.781_36;

    pub fn add(&mut self, octave: f32) {
        // Half of the weight is on the last 7 seconds of voice.
        self.heard.iter_mut().for_each(|h| *h *= 0.9995);
        let bin = ((octave - Self::LOWEST) * 32.0).clamp(0.0, 127.0) as usize;
        self.heard[bin] += 1.0;
        self.total = self.total * 0.9995 + 1.0;
        let mut below = 0.0;
        for (bin, heard) in self.heard.iter().enumerate() {
            if below + heard >= self.total / 2.0 {
                let median = Self::LOWEST + (bin as f32 + (self.total / 2.0 - below) / heard) / 32.0;
                let speed = (3.0 / self.total).max(0.02);
                self.octave += (median - self.octave) * speed.min(1.0);
                break;
            }
            below += heard;
        }
    }
}

impl Shifter {
    pub fn new() -> Self {
        let mut filter = [0.0; FIR];
        for (i, tap) in filter.iter_mut().enumerate() {
            let x = i as f32 - (FIR / 2) as f32;
            *tap = sinc(x * 2.0 * 1100.0 / SAMPLE_RATE as f32) * (0.5 + 0.5 * (PI * x / 21.0).cos());
        }
        let sum: f32 = filter.iter().sum();
        filter.iter_mut().for_each(|t| *t /= sum);
        let kernel = (0..PHASES)
            .map(|phase| {
                std::array::from_fn(|tap| {
                    let x = tap as f32 - (TAPS / 2 - 1) as f32 - phase as f32 / PHASES as f32;
                    sinc(x) * (0.5 + 0.5 * (PI * x / (TAPS / 2) as f32).cos())
                })
            })
            .collect();
        let mut shifter = Self {
            now: 0,
            input: vec![0.0; RING].into(),
            output: vec![0.0; RING].into(),
            low: vec![0.0; LOW_RING].into(),
            low_now: 0,
            filter,
            kernel,
            period: None,
            marks: [Mark::default(); MARKS],
            made: 0,
            next: 0.0,
            stretch: 1.0,
            grains: 0,
            center: Center::default(),
        };
        shifter.reset();
        shifter
    }

    /// Forgets everything, without allocating.
    pub fn reset(&mut self) {
        self.input.fill(0.0);
        self.output.fill(0.0);
        self.low.fill(0.0);
        // Far enough from zero for every position to be positive.
        self.now = RING as i64;
        self.low_now = self.now / DECIMATION as i64;
        self.period = None;
        let start = self.now as f64 - UNVOICED * 2.0;
        self.marks = [Mark { at: start, left: UNVOICED, right: UNVOICED, voiced: false }; MARKS];
        self.made = 1;
        self.next = self.now as f64 - DELAY as f64 + UNVOICED;
        self.stretch = 1.0;
        self.grains = 0;
        self.center = Center::default();
    }

    /// Hertz of the voice right now.
    pub fn pitch(&self) -> Option<f32> {
        self.period.map(|p| SAMPLE_RATE as f32 / p)
    }

    /// Hertz this person usually speaks at, once some voice has been heard.
    pub fn usual_pitch(&self) -> Option<f32> {
        (self.center.total > 0.0).then(|| self.center.octave.exp2())
    }

    pub fn process(&mut self, sample: f32, shift: impl Fn(&Self) -> Shift) -> f32 {
        self.input[(self.now & MASK) as usize] = sample;
        self.now += 1;
        if self.now % DECIMATION as i64 == 0 {
            self.add_low();
        }
        let playing = self.now - 1 - DELAY as i64;
        // A grain is laid down when the output reaches its beginning.
        while playing as f64 >= self.next - self.reach() {
            self.make_marks();
            let shift = shift(self);
            self.lay_grain(playing, shift);
        }
        std::mem::take(&mut self.output[(playing & MASK) as usize])
    }

    /// Longest half of a grain at the current pitch.
    fn reach(&self) -> f64 {
        self.period.map_or(UNVOICED, |p| f64::from(p) * 1.05 * self.stretch).max(UNVOICED)
    }

    fn add_low(&mut self) {
        let start = self.now - FIR as i64;
        let mut sum = 0.0;
        for (i, tap) in self.filter.iter().enumerate() {
            sum += tap * self.input[((start + i as i64) & MASK) as usize];
        }
        self.low[(self.low_now & LOW_MASK) as usize] = sum;
        self.low_now += 1;
        if self.low_now % HOP == 0 {
            self.find_pitch();
        }
    }

    /// Position in `low` of a position in the input.
    fn to_low(at: f64) -> f64 {
        // The filter looks 20 samples back, and `low[k]` was made at `4 (k + 1)`.
        (at + 1.0 + (FIR / 2) as f64) / DECIMATION as f64 - 1.0
    }

    /// Normalised correlation of the last 20 ms with what came before.
    fn find_pitch(&mut self) {
        let mut x = [0.0_f32; WINDOW + MAX_LAG + 1];
        let start = self.low_now - x.len() as i64;
        for (i, value) in x.iter_mut().enumerate() {
            *value = self.low[((start + i as i64) & LOW_MASK) as usize];
        }
        let mean = x.iter().sum::<f32>() / x.len() as f32;
        x.iter_mut().for_each(|v| *v -= mean);
        let base = MAX_LAG + 1;
        let recent = &x[base..];
        let energy = dot(recent, recent);
        // Under -70 dBFS there is nothing worth following.
        if energy < WINDOW as f32 * 1e-7 {
            self.period = None;
            return;
        }
        let mut found = [0.0_f32; MAX_LAG + 2];
        let mut before = dot(&x[base - MIN_LAG + 1..][..WINDOW], &x[base - MIN_LAG + 1..][..WINDOW]);
        for (lag, found) in found.iter_mut().enumerate().skip(MIN_LAG - 1) {
            let from = base - lag;
            if lag >= MIN_LAG {
                before += x[from] * x[from] - x[from + WINDOW] * x[from + WINDOW];
            }
            *found = dot(recent, &x[from..from + WINDOW]) / (energy * before.max(1e-9)).sqrt();
        }
        let is_peak = |lag: usize| found[lag] >= found[lag - 1] && found[lag] >= found[lag + 1];
        let known = self.period.map(|p| p / DECIMATION as f32);
        // Close to the last pitch is more likely, which avoids octave jumps.
        let score = |lag: usize| {
            let near = known.is_some_and(|k| (lag as f32 / k - 1.0).abs() < 0.2);
            found[lag] + if near { 0.08 } else { 0.0 }
        };
        let peaks = || (MIN_LAG..=MAX_LAG).filter(|&l| is_peak(l));
        let best = peaks().map(score).fold(0.0, f32::max);
        // Multiples of the period match as well; the shortest is the real one.
        let lag = peaks().find(|&l| score(l) > best * 0.88);
        let needed = if self.period.is_some() { 0.45 } else { 0.6 };
        self.period = lag.filter(|&l| found[l] > needed).map(|l| {
            let (a, b, c) = (found[l - 1], found[l], found[l + 1]);
            let bend = a - 2.0 * b + c;
            let offset = if bend < -1e-6 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
            (l as f32 + offset) * DECIMATION as f32
        });
        if let Some(hertz) = self.pitch()
            && best > 0.8
        {
            self.center.add(hertz.log2());
        }
    }

    fn mark(&self, back: usize) -> &Mark {
        &self.marks[(self.made - 1 - back) % MARKS]
    }

    /// Marks every grain that has been received whole.
    fn make_marks(&mut self) {
        loop {
            let last = *self.mark(0);
            let period = self.period.map(f64::from);
            let step = period.unwrap_or(UNVOICED);
            let expected = last.at + step;
            // A grain without pitch may be read faster, so it reaches further.
            let ahead = if period.is_some() { 1.05 } else { 1.75 };
            if expected + step * ahead + TAPS as f64 > self.now as f64 {
                return;
            }
            let at = match period {
                Some(period) => self.align(&last, expected, period),
                None => expected.round(),
            };
            let left = at - last.at;
            self.marks[(self.made - 1) % MARKS].right = left;
            self.marks[self.made % MARKS] = Mark { at, left, right: step, voiced: period.is_some() };
            self.made += 1;
        }
    }

    /// Moves a mark to the same point of the wave as the previous one.
    fn align(&self, last: &Mark, expected: f64, period: f64) -> f64 {
        let low = |i: i64| self.low[(i & LOW_MASK) as usize];
        let center = Self::to_low(expected).round() as i64;
        let period = period / DECIMATION as f64;
        if !last.voiced {
            // The first one goes on the strongest point, so grains hold the pulse.
            let half = (period / 2.0) as i64;
            let best = (center - half..=center + half).max_by(|&a, &b| low(a).abs().total_cmp(&low(b).abs()));
            return expected + ((best.unwrap_or(center) - center) * DECIMATION as i64) as f64;
        }
        let half = (period / 2.0).round() as i64;
        let range = ((period * 0.15).ceil() as i64).clamp(2, 30);
        let previous = Self::to_low(last.at).round() as i64;
        let mut scores = [0.0_f32; 63];
        let loudest = (center - half..=center + half).map(|i| low(i).abs()).fold(1e-9, f32::max);
        for (score, shift) in scores.iter_mut().zip(-range - 1..=range + 1) {
            let (mut product, mut a2, mut b2) = (0.0, 1e-9, 1e-9);
            for i in -half..=half {
                let (a, b) = (low(previous + i), low(center + shift + i));
                product += a * b;
                a2 += a * a;
                b2 += b * b;
            }
            // Slightly prefers the peak, so that small errors do not add up.
            *score = product / (a2 * b2).sqrt() + 0.1 * low(center + shift).abs() / loudest;
        }
        let count = (2 * range + 1) as usize;
        let best = (1..=count).max_by(|&a, &b| scores[a].total_cmp(&scores[b])).unwrap_or(1);
        let (a, b, c) = (scores[best - 1], scores[best], scores[best + 1]);
        let bend = a - 2.0 * b + c;
        let offset = if bend < -1e-6 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
        // From where the previous mark really was, not from its rounded place.
        let moved = (center + best as i64 - 1 - range - previous) as f64 + f64::from(offset);
        last.at + moved * DECIMATION as f64
    }

    fn lay_grain(&mut self, playing: i64, shift: Shift) {
        let nearest = (0..self.made.min(MARKS - 1))
            .map(|back| *self.mark(back))
            .min_by(|a, b| (a.at - self.next).abs().total_cmp(&(b.at - self.next).abs()));
        let Some(mark) = nearest else { return };
        let formant = f64::from(shift.formant.clamp(0.6, 1.7));
        let pitch = f64::from(shift.pitch.clamp(0.35, 3.5));
        self.stretch = (1.0 / formant).max(1.0);
        let (stretch, mut step, mut gain) = if mark.voiced {
            (1.0 / formant, mark.right / pitch, (formant / pitch).sqrt() as f32)
        } else {
            (1.0, mark.right, 1.0)
        };
        if mark.voiced && self.grains % 2 == 1 {
            gain *= 1.0 - shift.growl;
        }
        self.grains = self.grains.wrapping_add(1);
        let left = (mark.left * stretch).min(self.next - playing as f64).max(1.0);
        let right = (mark.right * stretch).min((RING - 2 * DELAY) as f64).max(1.0);
        let first = (self.next - left).ceil().max(playing as f64) as i64;
        for i in first..=(self.next + right).floor() as i64 {
            let distance = i as f64 - self.next;
            let across = distance / if distance < 0.0 { left } else { right };
            let window = 0.5 + 0.5 * (PI * across as f32).cos();
            self.output[(i & MASK) as usize] += gain * window * self.read(mark.at + distance * formant);
        }
        if !mark.voiced || (pitch - 1.0).abs() < 0.005 {
            // Nothing pulls the grains apart, so stay on the original timing.
            let limit = mark.right * 0.05;
            let off = mark.at - self.next;
            // Being a whole period late is fine: one vibration is like the next.
            step += (off - (off / mark.right).round() * mark.right).clamp(-limit, limit);
        }
        self.next += step.max(16.0);
    }

    /// The input between samples.
    fn read(&self, at: f64) -> f32 {
        let fine = (at * PHASES as f64).round() as i64;
        let first = fine.div_euclid(PHASES as i64) - (TAPS as i64 / 2 - 1);
        let row = &self.kernel[fine.rem_euclid(PHASES as i64) as usize];
        row.iter().enumerate().map(|(i, tap)| tap * self.input[((first + i as i64) & MASK) as usize]).sum()
    }
}

fn sinc(x: f32) -> f32 {
    if x.abs() < 1e-6 { 1.0 } else { (PI * x).sin() / (PI * x) }
}

/// In lanes, which the compiler can vectorise.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a, b) = (a.as_chunks::<8>().0, b.as_chunks::<8>().0);
    let mut lanes = [0.0_f32; 8];
    for (a, b) in a.iter().zip(b) {
        for i in 0..8 {
            lanes[i] += a[i] * b[i];
        }
    }
    lanes.iter().sum()
}
