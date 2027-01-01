//! Jitter buffer, clock-drift correction and loss concealment as one unit.
//!
//! Received frames sit on a timeline counted in the phone's samples. A read
//! position moves along it at the speed of the PC's sound device and is steered
//! so that frames arrive a chosen time before they are needed.
//!
//! The "margin" of a frame is how early it arrived: its place on the timeline
//! minus the sample leaving for the device at that moment. Network delay only
//! ever lowers the margin, so the largest margin of the last seconds shows the
//! difference between both clocks with the jitter filtered out.

use super::conceal::{Concealer, HISTORY};
use super::resample::{HALF, Kernel, TAPS};
use crate::{FRAME, SAMPLE_RATE};

const SLOTS: usize = 128;
const PLAY: usize = 8192;
/// Frame number given to the first frame, so that history can exist before it.
const ORIGIN: u64 = 1000;
/// Crossfade when the read position jumps, and where real audio follows
/// concealed audio.
const FADE: usize = 240;
const MS: f64 = SAMPLE_RATE as f64 / 1000.0;
/// Beyond this much extra delay, skipping is better than speeding up.
const SKIP_ABOVE: f64 = 60.0 * MS;
/// Frames before the delay is set for good, and the error worth a jump then.
const SETTLE: u32 = 40;
const SETTLE_ERROR: f64 = 4.0 * MS;
/// Smaller differences are left to the speed correction.
const WORTH_A_JUMP: f64 = 4.0 * MS;
const NONE: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BufferMode {
    Low,
    #[default]
    Balanced,
    Stable,
}

impl BufferMode {
    fn base_ms(self) -> f64 {
        match self {
            Self::Low => 20.0,
            Self::Balanced => 40.0,
            Self::Stable => 100.0,
        }
    }

    /// How far a bad network may push the delay up.
    fn max_ms(self) -> f64 {
        match self {
            Self::Low => 80.0,
            Self::Balanced => 150.0,
            Self::Stable => 300.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    /// Frames that had to be made up, over the last 5 seconds.
    pub loss_pct: f32,
    pub jitter_ms: f32,
    /// Average time between a frame arriving and being played.
    pub buffered_ms: f32,
    /// Speed correction in parts per million.
    pub correction_ppm: f32,
    pub target_ms: f32,
}

/// Everything that went wrong since the start, for tests.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Damage {
    pub gaps: u32,
    /// Frames made up to fill them.
    pub made_up: u32,
    /// Audio that was received and never played, to take delay back.
    pub skipped_ms: f64,
}

struct Slot {
    frame: u64,
    samples: [f32; FRAME],
}

pub struct Playout {
    kernel: Kernel,
    slots: Vec<Slot>,
    newest: Option<(u64, u32)>,
    /// Frames before this one never existed.
    first: u64,
    /// The phone was muted right after this frame, so what follows is not lost.
    paused_after: Option<u64>,

    /// What is actually played: real and concealed samples. Every sample is
    /// stored twice, `PLAY` apart, so that any window is contiguous.
    play: Vec<f32>,
    prepared: u64,
    concealer: Option<Concealer>,
    /// First frame of the gap being concealed right now.
    gap: Option<u64>,
    position: u64,
    fraction: f64,
    started: bool,
    /// Old audio fading out after a jump, and how much of it is used.
    tail: [f32; FADE],
    tail_used: usize,
    /// Margin of the newest frame, waiting to be looked at.
    pending: Option<(f64, bool)>,
    /// Frames left until the first impression of the delay is corrected.
    settling: u32,

    clock: Clock,
    outcomes: Outcomes,
    damage: Damage,
}

impl Default for Playout {
    fn default() -> Self {
        Self::new(BufferMode::default())
    }
}

impl Playout {
    pub fn new(mode: BufferMode) -> Self {
        Self {
            kernel: Kernel::new(1.0),
            slots: (0..SLOTS).map(|_| Slot { frame: NONE, samples: [0.0; FRAME] }).collect(),
            newest: None,
            first: ORIGIN,
            paused_after: None,
            play: vec![0.0; PLAY * 2],
            prepared: 0,
            concealer: None,
            gap: None,
            position: 0,
            fraction: 0.0,
            started: false,
            tail: [0.0; FADE],
            tail_used: FADE,
            pending: None,
            settling: 0,
            clock: Clock::new(mode),
            outcomes: Outcomes::default(),
            damage: Damage::default(),
        }
    }

    pub fn set_mode(&mut self, mode: BufferMode) {
        self.clock.mode = mode;
    }

    /// The sound device changed, and with it the delay. Devices swallow a gulp
    /// of audio when they start, so what is measured now is only trusted after
    /// a moment.
    pub fn output_changed(&mut self) {
        self.settling = SETTLE;
        self.clock.forget_delay();
    }

    /// Forgets the stream; the next frame starts a new one.
    pub fn reset(&mut self) {
        self.keep_tail();
        self.slots.iter_mut().for_each(|slot| slot.frame = NONE);
        self.play.fill(0.0);
        self.newest = None;
        self.paused_after = None;
        self.started = false;
        self.pending = None;
        // A phone that comes back is most likely on the same network.
        let (stalls, cover) = (self.clock.stalls, self.clock.cover);
        self.clock = Clock { stalls, cover, ..Clock::new(self.clock.mode) };
        self.outcomes = Outcomes::default();
    }

    pub fn stats(&self) -> Stats {
        Stats {
            loss_pct: self.outcomes.loss_pct(),
            jitter_ms: (self.clock.jitter / MS) as f32,
            buffered_ms: (self.clock.average / MS) as f32,
            correction_ppm: ((self.clock.ratio - 1.0) * 1e6) as f32,
            target_ms: (self.clock.target() / MS) as f32,
        }
    }

    pub fn damage(&self) -> Damage {
        self.damage
    }

    /// Adds a received frame. `lead` is how many rendered samples the device
    /// had not played yet when the frame arrived.
    pub fn push(&mut self, seq: u32, muted: bool, samples: &[f32; FRAME], lead: f64) {
        let frame = match self.newest {
            None => ORIGIN,
            Some((newest, newest_seq)) => {
                let delta = i64::from(seq.wrapping_sub(newest_seq) as i32);
                // While muted the count goes on without frames being sent.
                let muted_gap = self.paused_after.is_some() && delta > 0;
                if delta.unsigned_abs() >= SLOTS as u64 * 4 && !muted_gap {
                    // The phone started counting again.
                    self.reset();
                    ORIGIN
                } else if delta <= -(SLOTS as i64) {
                    return;
                } else {
                    newest.saturating_add_signed(delta)
                }
            }
        };
        let slot = &mut self.slots[frame as usize % SLOTS];
        if slot.frame == frame {
            return;
        }
        slot.frame = frame;
        slot.samples = *samples;

        let is_newest = self.newest.is_none_or(|(newest, _)| frame > newest);
        if is_newest {
            self.newest = Some((frame, seq));
            self.paused_after = muted.then_some(frame);
        }
        let start = (frame * FRAME as u64) as f64;
        if !self.started {
            // Fade in from silence, or from what is left of the last stream.
            self.keep_tail();
            self.started = true;
            self.settling = SETTLE;
            self.first = frame;
            self.clock.lead_peak = self.clock.lead_peak.max(lead);
            self.seek(start - self.clock.target() + lead);
        }
        let margin = start - (self.position as f64 + self.fraction - lead * self.clock.ratio);
        if self.settling == SETTLE / 2 {
            self.clock.forget_delay();
        }
        self.clock.observe(margin);
        if is_newest {
            let late = frame * (FRAME as u64) < self.prepared;
            self.pending = Some((margin, late));
        }
    }

    /// Produces the next samples. `lead` is how many earlier ones the device has
    /// not played yet.
    pub fn render(&mut self, out: &mut [f32], lead: f64) {
        self.resynchronize();
        self.clock.advance(out.len(), lead + out.len() as f64);
        self.render_plain(out);
        self.finish_fade(out);
    }

    fn render_plain(&mut self, out: &mut [f32]) {
        if !self.started {
            out.fill(0.0);
            return;
        }
        for value in out {
            while self.prepared <= self.position + HALF as u64 {
                self.prepare(true);
            }
            let start = (self.position as usize + 1 - HALF) % PLAY;
            let window = self.play[start..start + TAPS].try_into().expect("TAPS samples");
            *value = self.kernel.interpolate(window, self.fraction);
            self.fraction += self.clock.ratio;
            let whole = self.fraction as u64;
            self.position += whole;
            self.fraction -= whole as f64;
        }
    }

    /// Fixes with a jump what gentle speed changes cannot: audio that arrives
    /// after its turn, or a backlog that built up during a stall.
    fn resynchronize(&mut self) {
        let Some((margin, late)) = self.pending.take() else { return };
        let Some((newest, _)) = self.newest else { return };
        let target = self.clock.target();
        let now = self.position as f64 + self.fraction;
        if self.settling > 0 {
            self.settling -= 1;
            let error = self.clock.best_margin() - target;
            if self.settling == 0 && error.abs() > SETTLE_ERROR {
                return self.jump(now + error, now);
            }
        }
        let wanted = now + margin - target;
        if late {
            // Go back, but never to audio that was already heard.
            let unheard = self.gap.unwrap_or(newest) * FRAME as u64;
            let wanted = wanted.max(unheard as f64);
            if wanted < now {
                self.jump(wanted, now);
                self.clock.restart_envelope();
            }
        } else if margin > target + SKIP_ABOVE {
            self.jump(wanted, now);
        } else if let Some(gap) = self.gap {
            // A stall just ended, and everything that waited is here. If more
            // delay is wanted to hide the next one, now it costs nothing: play
            // what the gap left out instead of skipping it.
            let short = target - self.clock.best_margin();
            let wanted = (now - short).max((gap * FRAME as u64) as f64);
            if short > WORTH_A_JUMP && wanted < now {
                self.jump(wanted, now);
            }
        }
    }

    fn jump(&mut self, to: f64, now: f64) {
        self.damage.skipped_ms += (to - now).max(0.0) / MS;
        self.keep_tail();
        self.seek(to);
        self.clock.shift(to.round() - now);
    }

    /// Renders ahead what would have been played, to fade it out.
    fn keep_tail(&mut self) {
        let mut tail = [0.0; FADE];
        self.render_plain(&mut tail);
        // A jump may come while the previous one is still fading.
        self.finish_fade(&mut tail);
        self.tail = tail;
        self.tail_used = 0;
    }

    /// Blends the end of the last jump into `out`.
    fn finish_fade(&mut self, out: &mut [f32]) {
        for value in out {
            if self.tail_used == FADE {
                break;
            }
            let new = fade_in(self.tail_used);
            *value = *value * new + self.tail[self.tail_used] * (1.0 - new);
            self.tail_used += 1;
        }
    }

    fn seek(&mut self, to: f64) {
        self.position = to.round() as u64;
        self.fraction = 0.0;
        // Rebuild enough history for the filter and the concealer.
        let from = (self.position - (HISTORY + HALF) as u64) / FRAME as u64;
        self.prepared = from * FRAME as u64;
        self.concealer = Some(Concealer::silent());
        self.gap = None;
        // What the ring holds before that belongs to another moment. Silence in
        // its place keeps the concealer from repeating the seam between both.
        for at in self.prepared - HISTORY as u64..self.prepared {
            let at = at as usize % PLAY;
            self.play[at] = 0.0;
            self.play[at + PLAY] = 0.0;
        }
        while self.prepared + (FRAME as u64) <= self.position {
            self.prepare(false);
        }
    }

    /// Puts one more frame in the play buffer, real if possible.
    fn prepare(&mut self, count: bool) {
        let frame = self.prepared / FRAME as u64;
        let slot = &self.slots[frame as usize % SLOTS];
        let mut samples = [0.0; FRAME];
        let paused = self.paused_after.is_some_and(|last| frame > last);
        let exists = frame >= self.first && !paused;
        let mut lost = false;
        if slot.frame == frame {
            samples = slot.samples;
            if let Some(mut concealer) = self.concealer.take() {
                for (i, value) in samples[..FADE].iter_mut().enumerate() {
                    let new = fade_in(i);
                    *value = *value * new + concealer.next_sample() * (1.0 - new);
                }
            }
            self.gap = None;
        } else {
            if self.concealer.is_none() {
                let start = (self.prepared as usize - HISTORY) % PLAY;
                let history = self.play[start..start + HISTORY].try_into().expect("HISTORY samples");
                self.concealer = Some(Concealer::new(history));
            }
            let concealer = self.concealer.as_mut().expect("just made");
            samples.iter_mut().for_each(|s| *s = concealer.next_sample());
            if exists {
                self.gap.get_or_insert(frame);
                lost = true;
            }
        }
        if count && exists {
            self.outcomes.add(lost);
            self.damage.gaps += u32::from(lost && self.gap == Some(frame));
            self.damage.made_up += u32::from(lost);
        }
        for (i, value) in samples.into_iter().enumerate() {
            let at = (self.prepared as usize + i) % PLAY;
            self.play[at] = value;
            self.play[at + PLAY] = value;
        }
        self.prepared += FRAME as u64;
    }
}

fn fade_in(i: usize) -> f32 {
    let x = (i as f32 + 0.5) / FADE as f32;
    x * x * (3.0 - 2.0 * x)
}

/// Last 500 frames: which ones were lost.
#[derive(Default)]
struct Outcomes {
    lost: std::collections::VecDeque<bool>,
    count: usize,
}

impl Outcomes {
    fn add(&mut self, lost: bool) {
        if self.lost.len() == 500 && self.lost.pop_front() == Some(true) {
            self.count -= 1;
        }
        self.lost.push_back(lost);
        self.count += usize::from(lost);
    }

    fn loss_pct(&self) -> f32 {
        if self.lost.is_empty() { 0.0 } else { self.count as f32 * 100.0 / self.lost.len() as f32 }
    }
}

const BLOCK: u32 = 25;
const BLOCKS: usize = 8;
/// Proportional and integral gains, critically damped with a 20 s period.
const KP: f64 = 0.1 / SAMPLE_RATE as f64;
const KI: f64 = 0.0025 / SAMPLE_RATE as f64;
/// 0.3 % is well under what an ear notices in speech or music.
const MAX_CORRECTION: f64 = 3e-3;
const MAX_DRIFT: f64 = 6e-4;
/// Errors under 0.3 ms are measurement noise.
const DEAD_BAND: f64 = 0.3 * MS;
const LATENESS_BINS: usize = 400;
/// Frames in each step of the memory for stalls, a second, and its length.
const STALL_STEP: u32 = 100;
const STALL_MEMORY: usize = 30;
/// How fast the delay kept for stalls goes away afterwards: 2 ms per second,
/// which the speed correction can follow.
const STALL_RELEASE: f64 = 2.0 * MS / STALL_STEP as f64;

/// Follows the phone's clock and the network's jitter.
struct Clock {
    mode: BufferMode,
    ratio: f64,
    drift: f64,
    /// Largest margin of each recent block of frames; the last one is filling.
    blocks: [f64; BLOCKS],
    in_block: u32,
    /// How often frames arrive N ms later than the best ones, fading with time.
    lateness: [f32; LATENESS_BINS],
    /// Worst lateness of each of the last seconds; the last one is filling. A
    /// phone whose radio leaves once a second is late in one frame of a hundred,
    /// too few for `lateness` to see them all.
    stalls: [f64; STALL_MEMORY],
    in_step: u32,
    /// Lateness that the delay covers because of them.
    cover: f64,
    /// Highest number of samples waiting in the device's queue.
    lead_peak: f64,
    average: f64,
    last_margin: Option<f64>,
    jitter: f64,
    /// Samples rendered since the last frame arrived.
    since_frame: usize,
}

impl Clock {
    fn new(mode: BufferMode) -> Self {
        let mut lateness = [0.0; LATENESS_BINS];
        lateness[0] = 300.0;
        Self {
            mode,
            ratio: 1.0,
            drift: 0.0,
            blocks: [f64::MIN; BLOCKS],
            in_block: 0,
            lateness,
            stalls: [0.0; STALL_MEMORY],
            in_step: 0,
            cover: 0.0,
            lead_peak: 0.0,
            average: 0.0,
            last_margin: None,
            jitter: 0.0,
            since_frame: 0,
        }
    }

    fn best_margin(&self) -> f64 {
        self.blocks.iter().copied().fold(f64::MIN, f64::max)
    }

    fn observe(&mut self, margin: f64) {
        self.since_frame = 0;
        if self.in_block == BLOCK {
            self.blocks.rotate_left(1);
            self.blocks[BLOCKS - 1] = f64::MIN;
            self.in_block = 0;
        }
        self.in_block += 1;
        let block = &mut self.blocks[BLOCKS - 1];
        *block = block.max(margin);

        // After a stall frames come in a rush, each less late than the one
        // before. That is one event, already counted with its first frame.
        let catching_up = self.last_margin.is_some_and(|last| margin - last > 5.0 * MS);
        let late = if catching_up { 0.0 } else { self.best_margin() - margin };
        // A buffer cannot hide very long stalls, so they do not enlarge it.
        if late < self.mode.max_ms() * MS - self.lead_peak {
            for bin in &mut self.lateness {
                *bin *= 0.9995;
            }
            self.lateness[(late / MS) as usize] += 1.0;
            self.remember_stall(late);
        }

        match self.last_margin.replace(margin) {
            Some(last) => {
                self.jitter += ((margin - last).abs() - self.jitter) / 16.0;
                self.average += (margin - self.average) / 32.0;
            }
            None => self.average = margin,
        }
    }

    fn remember_stall(&mut self, late: f64) {
        if self.in_step == STALL_STEP {
            self.stalls.rotate_left(1);
            self.stalls[STALL_MEMORY - 1] = 0.0;
            self.in_step = 0;
        }
        self.in_step += 1;
        let newest = &mut self.stalls[STALL_MEMORY - 1];
        *newest = newest.max(late);
        // The second worst: what happened once may not come back.
        let (mut worst, mut second) = (0.0_f64, 0.0_f64);
        for stall in self.stalls {
            second = second.max(stall.min(worst));
            worst = worst.max(stall);
        }
        let wanted = if second > 0.0 { second + 2.0 * MS } else { 0.0 };
        self.cover = wanted.max(self.cover - STALL_RELEASE);
    }

    fn forget_delay(&mut self) {
        self.blocks = [f64::MIN; BLOCKS];
        self.lead_peak = 0.0;
        self.last_margin = None;
    }

    /// The delay of the network changed: what was learned about the best case
    /// no longer holds.
    fn restart_envelope(&mut self) {
        self.blocks = [f64::MIN; BLOCKS];
        self.blocks[BLOCKS - 1] = self.last_margin.unwrap_or(f64::MIN);
    }

    /// Delay that 99.5 % of the recent frames stay under.
    fn usual_lateness(&self) -> f64 {
        let allowed = self.lateness.iter().sum::<f32>() * 0.005;
        let mut above = 0.0;
        for (ms, weight) in self.lateness.iter().enumerate().rev() {
            above += weight;
            if above > allowed {
                return if ms == 0 { 0.0 } else { (ms + 1) as f64 * MS };
            }
        }
        0.0
    }

    /// Margin the best frames should have.
    fn target(&self) -> f64 {
        let needed = self.lead_peak + HALF as f64 + MS + self.usual_lateness().max(self.cover);
        needed.clamp(self.mode.base_ms() * MS, self.mode.max_ms() * MS)
    }

    /// The read position moved by `samples` on its own.
    fn shift(&mut self, samples: f64) {
        for block in &mut self.blocks {
            *block -= samples;
        }
        self.average -= samples;
        self.last_margin = self.last_margin.map(|m| m - samples);
    }

    fn advance(&mut self, samples: usize, lead: f64) {
        self.lead_peak =
            if lead > self.lead_peak { lead } else { self.lead_peak + (lead - self.lead_peak) * 0.0005 };
        self.since_frame += samples;
        let best = self.best_margin();
        // With no news, keep the learned drift and stop correcting.
        let error = if best == f64::MIN || self.since_frame > SAMPLE_RATE as usize / 2 {
            0.0
        } else {
            let error = best - self.target();
            error.signum() * (error.abs() - DEAD_BAND).max(0.0)
        };
        let seconds = samples as f64 / f64::from(SAMPLE_RATE);
        // Large errors come from the network, not from the clocks.
        let clock_error = if error.abs() < 5.0 * MS { error } else { 0.0 };
        self.drift = (self.drift + KI * clock_error * seconds).clamp(-MAX_DRIFT, MAX_DRIFT);
        let wanted = 1.0 + (KP * error + self.drift).clamp(-MAX_CORRECTION, MAX_CORRECTION);
        self.ratio += (wanted - self.ratio) * (seconds * 5.0).min(1.0);
        if (self.ratio - wanted).abs() < 1e-9 {
            self.ratio = wanted;
        }
    }
}
