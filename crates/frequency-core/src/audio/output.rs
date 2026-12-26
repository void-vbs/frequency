//! The bridge to the sound device: a lock-free queue plus the device's clock.

use crate::SAMPLE_RATE;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

/// Spare audio kept in the queue so a late wake-up of our thread is not heard.
const SAFETY_MS: f64 = 3.0;
const MAX_SAFETY_MS: f64 = 20.0;

/// Samples a gap takes to fade in, and how fast it faded out.
const RESUME: f32 = 128.0;
const DECAY: f32 = 0.98;

struct Stamp {
    at: Instant,
    /// Samples played in total, including this callback.
    played: u64,
    block: usize,
}

/// The device's side. `fill` is safe to call from a real-time callback: it does
/// not lock, allocate or wait.
pub struct OutputFeed {
    samples: rtrb::Consumer<f32>,
    stamps: rtrb::Producer<Stamp>,
    underruns: Arc<AtomicU32>,
    played: u64,
    last: f32,
    /// What is left of the sound before a gap, while it fades out.
    fading: f32,
    /// 0 during a gap, 1 when playing normally.
    presence: f32,
}

impl OutputFeed {
    pub fn fill(&mut self, out: &mut [f32]) {
        let got = self.samples.pop_partial_slice(out).0.len();
        self.played += got as u64;
        if got > 0 {
            for value in &mut out[..got] {
                // After a gap, come back gradually from where it faded to.
                self.presence = (self.presence + 1.0 / RESUME).min(1.0);
                if self.presence < 1.0 {
                    self.fading *= DECAY;
                    *value = *value * self.presence + self.fading * (1.0 - self.presence);
                }
            }
            self.last = out[got - 1];
        }
        if got < out.len() {
            if self.presence > 0.0 {
                self.underruns.fetch_add(1, Ordering::Relaxed);
                self.presence = 0.0;
                self.fading = self.last;
            }
            for value in &mut out[got..] {
                self.fading *= DECAY;
                *value = self.fading;
            }
        }
        let _ = self.stamps.push(Stamp { at: Instant::now(), played: self.played, block: out.len() });
    }
}

/// The processing thread's side.
pub(crate) struct OutputQueue {
    samples: rtrb::Producer<f32>,
    stamps: rtrb::Consumer<Stamp>,
    underruns: Arc<AtomicU32>,
    seen_underruns: u32,
    safety_ms: f64,
    pub rate: u32,
    pushed: u64,
    block: usize,
    /// Smoothed idea of when how many samples had been played.
    clock: Option<(Instant, f64)>,
}

pub(crate) fn output(rate: u32) -> (OutputQueue, OutputFeed) {
    let (samples, out) = rtrb::RingBuffer::new(rate as usize / 2);
    let (stamp, stamps) = rtrb::RingBuffer::new(256);
    let underruns = Arc::new(AtomicU32::new(0));
    let queue = OutputQueue {
        samples,
        stamps,
        underruns: underruns.clone(),
        seen_underruns: 0,
        safety_ms: SAFETY_MS,
        rate,
        pushed: 0,
        block: rate as usize / 100,
        clock: None,
    };
    let feed = OutputFeed {
        samples: out,
        stamps: stamp,
        underruns,
        played: 0,
        last: 0.0,
        fading: 0.0,
        presence: 0.0,
    };
    (queue, feed)
}

impl OutputQueue {
    fn ms(&self, ms: f64) -> f64 {
        ms * f64::from(self.rate) / 1000.0
    }

    /// Reads what the device reported since the last call.
    pub fn update(&mut self) {
        while let Ok(stamp) = self.stamps.pop() {
            self.block = stamp.block.max(self.block - self.block / 200);
            let reported = stamp.played as f64;
            let smooth = match self.clock {
                Some((at, played)) => {
                    let expected = played + self.ms(stamp.at.duration_since(at).as_secs_f64() * 1000.0);
                    let off = reported - expected;
                    if off.abs() > self.ms(8.0) { reported } else { expected + off * 0.1 }
                }
                None => reported,
            };
            self.clock = Some((stamp.at, smooth));
        }
        let underruns = self.underruns.load(Ordering::Relaxed);
        if underruns != self.seen_underruns {
            self.seen_underruns = underruns;
            self.safety_ms = (self.safety_ms + 2.0).min(MAX_SAFETY_MS);
        }
    }

    /// Rendered 48 kHz samples not played yet at `at`.
    pub fn lead(&self, at: Instant) -> f64 {
        let Some((stamp, played)) = self.clock else { return self.pushed as f64 };
        let elapsed = if at >= stamp { (at - stamp).as_secs_f64() } else { -(stamp - at).as_secs_f64() };
        // Do not extrapolate far if the device stopped calling.
        let played = played + elapsed.clamp(-0.1, 0.1) * f64::from(self.rate);
        (self.pushed as f64 - played) * f64::from(SAMPLE_RATE) / f64::from(self.rate)
    }

    pub fn wants_more(&self) -> bool {
        let filled = self.samples.buffer().capacity() - self.samples.slots();
        (filled as f64) < self.block as f64 + self.ms(self.safety_ms)
    }

    pub fn push(&mut self, samples: &[f32]) {
        let (pushed, _) = self.samples.push_partial_slice(samples);
        self.pushed += pushed.len() as u64;
    }

    pub fn underruns(&self) -> u32 {
        self.seen_underruns
    }

    pub fn block_ms(&self) -> f32 {
        self.block as f32 * 1000.0 / self.rate as f32
    }

    pub fn is_closed(&self) -> bool {
        self.samples.is_abandoned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn largest_step(samples: &[f32]) -> f32 {
        samples.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn small_blocks_come_back_smoothly_too() {
        let (mut queue, mut feed) = output(48_000);
        queue.push(&[0.8; 160]);
        let mut heard = [0.0; 640];
        for (i, block) in heard.as_chunks_mut::<32>().0.iter_mut().enumerate() {
            if i == 6 {
                queue.push(&[-0.8; 500]);
            }
            feed.fill(block);
        }
        assert_eq!(heard[639], -0.8);
        assert!(largest_step(&heard[130..]) < 0.03, "{}", largest_step(&heard[130..]));
    }

    #[test]
    fn plays_in_order_and_fades_when_empty() {
        let (mut queue, mut feed) = output(48_000);
        let mut out = [1.0; 4];
        feed.fill(&mut out);
        assert_eq!(out, [0.0; 4], "silence before the start");
        queue.push(&[0.5; 1002]);
        let mut heard = vec![0.0; 1000];
        feed.fill(&mut heard);
        assert_eq!(heard[999], 0.5);
        feed.fill(&mut out);
        assert_eq!(out[1], 0.5);
        assert!(out[2] < 0.5 && out[3] < out[2] && out[3] > 0.4, "no sudden drop");
        queue.push(&[-0.5; 400]);
        heard.truncate(400);
        feed.fill(&mut heard);
        assert!((heard[0] - out[3]).abs() < 0.03, "no sudden return");
        assert!(largest_step(&heard) < 0.03);
        assert_eq!(heard[399], -0.5);
        queue.update();
        assert_eq!(queue.underruns(), 1);
        assert!(queue.wants_more());
        queue.push(&vec![0.0; 2000]);
        assert!(!queue.wants_more());
        drop(feed);
        assert!(queue.is_closed());
    }
}
