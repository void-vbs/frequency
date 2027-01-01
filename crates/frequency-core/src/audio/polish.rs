//! What a studio does to a voice: takes out rumble, evens the volume, tames the
//! peaks and adds a little air. It adds no delay, and it only learns the volume
//! from speech, so it does not raise the noise between sentences.
//!
//! What makes a quiet voice loud would do the same to a knock on the table or a
//! click of the mouse. So after a pause every sound waits aside, much lower,
//! for the few hundredths of a second that tell a voice from a knock.

use super::from_db;
use super::voice::effects::Biquad;

/// Loudness that speech is brought to, in dBFS (RMS).
const TARGET: f32 = -20.0;
const MOST_DOWN: f32 = -10.0;
const MOST_UP: f32 = 18.0;
/// Under this there is no speech worth following.
const SILENCE: f32 = -55.0;
/// Speech stands at least this much above the quiet moments. To be let through,
/// though not to learn from it, half is enough.
const ABOVE_FLOOR: f32 = 12.0;
/// Under this the floor makes no difference, and a pause or a gap in the network
/// would only make the room's noise look like speech when it comes back.
const LOWEST_FLOOR: f32 = SILENCE - ABOVE_FLOOR;
/// What is this close to how loud somebody talks, in dB, is them too.
const LIKE_SPEECH: f32 = 6.0;
/// Level is looked at every 10 ms.
const HOP: u32 = 480;
/// Looks that a sound has to hold for to be a voice. A knock fades at once.
const HOLDS: u32 = 3;
const FADES: f32 = 2.0;
/// Looks without a voice that make a pause.
const PAUSE: u32 = 40;
/// Volume of what has not proved to be a voice, -15 dB.
const ASIDE: f32 = 0.178;
/// The compressor starts here, 3:1, with a soft knee.
const THRESHOLD: f32 = -20.0;
const KNEE: f32 = 8.0;
const SLOPE: f32 = 1.0 - 1.0 / 3.0;

pub struct Polish {
    wanted: bool,
    /// From 0, untouched, to 1.
    mix: f32,
    rumble: Biquad,
    mud: Biquad,
    air: Biquad,
    /// Mean square being gathered.
    energy: f32,
    count: u32,
    /// Level of the quiet moments, in dBFS.
    floor: f32,
    /// The look before this one, and for how many the sound has held.
    before: f32,
    held: u32,
    /// Looks since the last voice.
    quiet: u32,
    /// Follows from `ASIDE` to 1 whether somebody is talking.
    presence: f32,
    speech: f32,
    /// Volume in dB, and the linear one that follows it sample by sample.
    level_db: f32,
    level: f32,
    /// What the compressor sees.
    peak: f32,
    reduction_db: f32,
}

impl Default for Polish {
    fn default() -> Self {
        Self {
            wanted: false,
            mix: 0.0,
            rumble: Biquad::high_pass(75.0, 0.707),
            mud: Biquad::peak(280.0, 1.0, -2.0),
            air: Biquad::high_shelf(5500.0, 3.0),
            energy: 0.0,
            count: 0,
            // A room with some noise, until this one is known.
            floor: -50.0,
            before: -100.0,
            held: 0,
            quiet: PAUSE,
            presence: ASIDE,
            speech: TARGET,
            level_db: 0.0,
            level: 1.0,
            peak: 0.0,
            reduction_db: 0.0,
        }
    }
}

impl Polish {
    pub fn set(&mut self, on: bool) {
        if on && !self.wanted && self.mix == 0.0 {
            *self = Self::default();
        }
        self.wanted = on;
    }

    pub fn process(&mut self, samples: &mut [f32]) {
        if !self.wanted && self.mix == 0.0 {
            return;
        }
        // Coefficients of 4 and 150 ms.
        let (attack, release) = (0.0052, 0.000_139);
        // And of 8 and 150 ms.
        let (come, go) = (0.0026, 0.000_139);
        let step = if self.wanted { 1.0 } else { -1.0 } / 960.0;
        for sample in samples {
            let clean = self.mud.process(self.rumble.process(*sample));
            self.follow(clean);
            self.level += (from_db(self.level_db) - self.level) * 0.001;
            self.presence +=
                if self.quiet < PAUSE { (1.0 - self.presence) * come } else { (ASIDE - self.presence) * go };
            let even = clean * self.level * self.presence;

            self.peak = even.abs().max(self.peak * 0.9995);
            let over = super::to_db(self.peak * 0.707) - THRESHOLD;
            let wanted = if over <= -KNEE / 2.0 {
                0.0
            } else if over < KNEE / 2.0 {
                SLOPE * (over + KNEE / 2.0).powi(2) / (2.0 * KNEE)
            } else {
                SLOPE * over
            };
            let speed = if wanted > self.reduction_db { attack } else { release };
            self.reduction_db += (wanted - self.reduction_db) * speed;
            // Gives back the usual reduction of speech at the target.
            let wet = self.air.process(even * from_db(7.0 - self.reduction_db));

            self.mix = (self.mix + step).clamp(0.0, 1.0);
            *sample += (wet - *sample) * self.mix;
        }
    }

    /// Learns how loud this person speaks.
    fn follow(&mut self, sample: f32) {
        self.energy += sample * sample;
        self.count += 1;
        if self.count < HOP {
            return;
        }
        let now = super::to_db((self.energy / HOP as f32).sqrt());
        (self.energy, self.count) = (0.0, 0);
        // It falls 30 dB a second, so that a gap in the network changes little,
        // and rises 6.
        self.floor = now.clamp(self.floor - 0.3, self.floor + 0.06).max(LOWEST_FLOOR);
        // A long note ends up looking like the floor, but not its loudness.
        let least = (self.floor + ABOVE_FLOOR / 2.0).min(self.speech - LIKE_SPEECH);
        let sounds = now > SILENCE.max(least);
        let holds = sounds && now > self.before - FADES;
        self.before = now;
        self.held = if holds { self.held + 1 } else { 0 };
        self.quiet = if self.held >= HOLDS { 0 } else { (self.quiet + 1).min(PAUSE) };
        if !sounds || now < self.floor + ABOVE_FLOOR || self.quiet == PAUSE {
            return;
        }
        // Loud syllables say more about the volume than the quiet ones.
        self.speech += (now - self.speech) * if now > self.speech { 0.05 } else { 0.008 };
        let wanted = (TARGET - self.speech).clamp(MOST_DOWN, MOST_UP);
        self.level_db += (wanted - self.level_db).clamp(-0.15, 0.06);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;

    /// Syllables of 200 ms with pauses, over a constant hum.
    fn speech(seconds: usize, amplitude: f32, hum: f32) -> Vec<f32> {
        (0..seconds * SAMPLE_RATE as usize)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                let open = (t * 2.5).fract();
                let syllable = if open < 0.5 { (open * 2.0 * std::f32::consts::PI).sin() } else { 0.0 };
                let voice: f32 =
                    (1..9).map(|n| (t * 150.0 * n as f32 * std::f32::consts::TAU).sin() / n as f32).sum();
                amplitude * syllable * voice * 0.4 + hum * (t * 400.0 * std::f32::consts::TAU).sin()
            })
            .collect()
    }

    fn rms_db(samples: &[f32]) -> f32 {
        crate::audio::to_db((samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt())
    }

    fn run(mut data: Vec<f32>) -> Vec<f32> {
        let mut polish = Polish::default();
        polish.set(true);
        data.chunks_mut(120).for_each(|b| polish.process(b));
        assert!(data.iter().all(|s| s.is_finite()));
        data
    }

    #[test]
    fn quiet_and_loud_people_end_up_alike() {
        let end = |amplitude| rms_db(&run(speech(16, amplitude, 0.0))[12 * 48_000..]);
        let (quiet, loud) = (end(0.05), end(0.8));
        println!("{quiet:.1} {loud:.1}");
        assert!((quiet - loud).abs() < 4.0, "24 dB apart before");
        assert!((-26.0..-16.0).contains(&quiet));
    }

    #[test]
    fn noise_alone_is_not_raised() {
        let hum = (0..10 * 48_000).map(|i| 0.004 * (i as f32 * 0.05).sin()).collect();
        let out = run(hum);
        // Only the fixed part of the compressor, and not the 18 dB it could add.
        assert!(rms_db(&out[9 * 48_000..]) < -51.0 + 8.0, "{}", rms_db(&out[9 * 48_000..]));
    }

    /// Dull noise of a room, with this level.
    fn room(seconds: usize, level_db: f32) -> Vec<f32> {
        let (mut x, mut low) = (1_u32, 0.0);
        let noise: Vec<f32> = (0..seconds * 48_000)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                low += 0.2 * (x as f32 / u32::MAX as f32 - 0.5 - low);
                low
            })
            .collect();
        let gain = from_db(level_db - rms_db(&noise));
        noise.into_iter().map(|s| s * gain).collect()
    }

    #[test]
    fn noise_is_not_raised_after_silence_or_gaps() {
        for (name, silent) in [
            ("the start", (|i| i < 3 * 48_000) as fn(usize) -> bool),
            ("gaps in the network", |i| i % 48_000 < 4800),
        ] {
            let mut data = room(12, -48.0);
            data.iter_mut().enumerate().filter(|(i, _)| silent(*i)).for_each(|(_, s)| *s = 0.0);
            let out = rms_db(&run(data)[10 * 48_000 + 24_000..11 * 48_000]);
            println!("noise after {name}: {out:.1}");
            assert!(out < -48.0 + 3.0, "{out} after {name}");
        }
    }

    #[test]
    fn a_voice_comes_through_at_once_even_in_a_noisy_room() {
        let mut data = room(4, -45.0);
        let voice: Vec<f32> = (0..96_000).map(|i| 0.03 * (i as f32 * 0.02).sin()).collect();
        data[96_000..].iter_mut().zip(&voice).for_each(|(s, v)| *s += v);
        let out = run(data);
        let (start, later) = (rms_db(&out[96_000 + 2880..][..1440]), rms_db(&out[96_000 + 4800..][..9600]));
        assert!(start > later - 2.0, "{start} and then {later}");
    }

    #[test]
    fn a_long_note_does_not_fade() {
        let mut data = speech(6, 0.3, 0.0);
        data.extend((0..10 * 48_000).map(|i| 0.1 * (i as f32 * 0.03).sin()));
        let out = run(data);
        let (start, end) = (rms_db(&out[7 * 48_000..8 * 48_000]), rms_db(&out[15 * 48_000..]));
        assert!((start - end).abs() < 2.0, "{start} and then {end}");
    }

    #[test]
    fn rumble_goes_away_and_switching_never_clicks() {
        let rumble: Vec<f32> =
            (0..48_000).map(|i| 0.1 * (i as f32 * 30.0 / 48_000.0 * std::f32::consts::TAU).sin()).collect();
        assert!(rms_db(&run(rumble.clone())[24_000..]) < rms_db(&rumble) - 8.0);

        let mut polish = Polish::default();
        let mut data: Vec<f32> = (0..96_000).map(|i| 0.2 * (i as f32 * 0.02).sin()).collect();
        let before = data.clone();
        for (i, block) in data.chunks_mut(120).enumerate() {
            polish.set((200..500).contains(&i));
            polish.process(block);
        }
        assert_eq!(data[..200 * 120], before[..200 * 120]);
        assert_eq!(data[520 * 120..], before[520 * 120..]);
        let step = data.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step < 0.02, "{step}");
    }
}
