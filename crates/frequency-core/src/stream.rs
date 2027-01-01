//! What goes on the network for every 10 ms of sound, and how the phone holds
//! back when the network chokes. There are no sockets or clocks here, so tests
//! can run it in simulated time.

use crate::FRAME;
use crate::codec::{Decoder, Encoder, OpusFrame};
use crate::protocol::{AUDIO_BODY, MAX_BUNDLE, OpusFrames, encode_audio, encode_opus};

/// Earlier frames that travel again in every packet, in case theirs was lost.
const COPIES: usize = 3;
/// PCM is too big to share a packet, so every frame is sent again this many
/// frames later. Wi-Fi loses packets in bursts, so not right away.
const REPEAT_AFTER: usize = 2;
/// Frames per packet while the network is slow. Two bundles fit in one packet,
/// so each frame still travels twice.
const SLOW_BUNDLE: u32 = MAX_BUNDLE as u32 / 2;

/// How much the network takes right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Rhythm {
    #[default]
    Normal,
    /// Answers are late: fewer packets, since each one costs Wi-Fi about the
    /// same whatever its size.
    Slow,
    /// Nothing gets through. More audio would only wait in some queue, be too
    /// old on arrival, and delay what comes after it.
    Stopped,
}

/// Milliseconds since the newest ping that was answered.
const SLOW_AFTER: u64 = 650;
const STOP_AFTER: u64 = 1500;
const CALM: u64 = 400;
/// When even the fastest of the last answers took this long, packets are waiting
/// in a queue. A stall of the radio delays one answer, not two in a row.
const QUEUED: u32 = 50;
/// With this much waiting, more audio would be too late to be heard.
const TOO_QUEUED: u32 = 300;
/// Time without packets waiting before going back to normal. It doubles, up to
/// the second value, if going back turns out to be too soon.
const SLOW_FOR: u64 = 5000;
const SLOW_FOR_MAX: u64 = 40_000;
const TOO_SOON: u64 = 30_000;

/// Learns how the network is doing from the answers to the pings.
pub struct Pace {
    answered: u64,
    round_trips: Median,
    rhythm: Rhythm,
    /// When the network was last seen choking.
    choked: u64,
    /// How long to wait after that, and since when it is normal again.
    slow_for: u64,
    normal_since: Option<u64>,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            answered: 0,
            round_trips: Median::default(),
            rhythm: Rhythm::Normal,
            choked: 0,
            slow_for: SLOW_FOR,
            normal_since: None,
        }
    }
}

impl Pace {
    /// The PC answered the ping sent at `sent`. Times in ms, by the same clock.
    pub fn answer(&mut self, sent: u64, now: u64) {
        self.answered = self.answered.max(sent.min(now));
        self.round_trips.add(u32::try_from(now.saturating_sub(sent)).unwrap_or(u32::MAX));
    }

    pub fn rhythm(&mut self, now: u64) -> Rhythm {
        let waiting = now.saturating_sub(self.answered);
        let was = self.rhythm;
        let queued = self.round_trips.fastest_of_last(2).unwrap_or(0);
        if waiting > STOP_AFTER || queued > TOO_QUEUED {
            self.choked = now;
            self.rhythm = Rhythm::Stopped;
        } else if waiting > SLOW_AFTER || queued > QUEUED {
            self.choked = now;
            self.rhythm = self.rhythm.max(Rhythm::Slow);
        } else if waiting < CALM && self.rhythm != Rhythm::Normal {
            self.rhythm = Rhythm::Slow;
            if now.saturating_sub(self.choked) > self.slow_for {
                self.rhythm = Rhythm::Normal;
                self.normal_since = Some(now);
            }
        }
        if was == Rhythm::Normal && self.rhythm != Rhythm::Normal {
            let soon = self.normal_since.is_some_and(|since| now.saturating_sub(since) < TOO_SOON);
            self.slow_for = if soon { (self.slow_for * 2).min(SLOW_FOR_MAX) } else { SLOW_FOR };
        }
        self.rhythm
    }

    /// Usual round trip of the last second, or the wait so far when no answer comes.
    pub fn round_trip(&self, now: u64) -> Option<u32> {
        let waiting = now.saturating_sub(self.answered);
        let usual = self.round_trips.get()?;
        Some(if waiting > SLOW_AFTER { usual.max(u32::try_from(waiting).unwrap_or(u32::MAX)) } else { usual })
    }
}

/// Middle of the last five values, so that a single hiccup does not show.
#[derive(Default)]
pub struct Median {
    last: [u32; 5],
    count: usize,
}

impl Median {
    pub fn add(&mut self, value: u32) {
        self.last[self.count % self.last.len()] = value;
        self.count += 1;
    }

    fn fastest_of_last(&self, n: usize) -> Option<u32> {
        let len = self.last.len();
        (self.count >= n).then(|| (1..=n).map(|i| self.last[(self.count - i) % len]).min())?
    }

    pub fn get(&self) -> Option<u32> {
        let mut sorted = self.last;
        let sorted = &mut sorted[..self.count.min(self.last.len())];
        sorted.sort_unstable();
        sorted.get(sorted.len() / 2).copied()
    }
}

struct Stored<T> {
    muted: bool,
    sent: bool,
    data: T,
}

/// The phone's side. Frames are kept newest first, with a hole where there was
/// nothing to send.
pub struct Outbox {
    frames: Frames,
    turn: u32,
}

#[allow(clippy::large_enum_variant)] // There is only one, and it never moves.
enum Frames {
    /// For a PC that does not know Opus.
    Pcm([Option<Stored<[i16; FRAME]>>; REPEAT_AFTER + 1]),
    Opus(Encoder, [Option<Stored<OpusFrame>>; MAX_BUNDLE]),
}

impl Outbox {
    /// `opus` is what the PC said it understands.
    pub fn new(opus: bool) -> Self {
        let frames = match opus.then(Encoder::new).flatten() {
            Some(encoder) => Frames::Opus(encoder, Default::default()),
            None => Frames::Pcm(Default::default()),
        };
        Self { frames, turn: 0 }
    }

    pub fn is_opus(&self) -> bool {
        matches!(self.frames, Frames::Opus(..))
    }

    /// Takes one frame, or nothing new, and sends what is due. `send` gets the
    /// contents of a packet and returns false when the system has no room for
    /// it, which means that earlier ones are still waiting for the radio.
    pub fn push(
        &mut self,
        seq: u32,
        frame: Option<(bool, &[i16; FRAME])>,
        rhythm: Rhythm,
        mut send: impl FnMut(&[u8]) -> bool,
    ) {
        self.turn = self.turn.wrapping_add(1);
        match &mut self.frames {
            Frames::Pcm(frames) => {
                frames.rotate_right(1);
                frames[0] = frame.map(|(muted, data)| Stored { muted, sent: false, data: *data });
                if rhythm == Rhythm::Stopped {
                    return;
                }
                let mut room = true;
                let repeat = (rhythm == Rhythm::Normal).then_some(REPEAT_AFTER);
                for age in [Some(0), repeat].into_iter().flatten() {
                    if let Some(frame) = &frames[age]
                        && room
                    {
                        let mut body = [0; AUDIO_BODY];
                        encode_audio(&mut body, seq.wrapping_sub(age as u32), frame.muted, &frame.data);
                        room = send(&body);
                    }
                }
            }
            Frames::Opus(encoder, frames) => {
                frames.rotate_right(1);
                frames[0] = frame.and_then(|(muted, samples)| {
                    Some(Stored { muted, sent: false, data: encoder.encode(samples)? })
                });
                let (due, copies) = match rhythm {
                    Rhythm::Normal => (true, COPIES),
                    Rhythm::Slow => (self.turn.is_multiple_of(SLOW_BUNDLE), MAX_BUNDLE),
                    Rhythm::Stopped => (false, 0),
                };
                if !due {
                    return;
                }
                let mut body = Vec::with_capacity(crate::protocol::MAX_PACKET);
                encode_opus(
                    &mut body,
                    seq,
                    // Oldest first, as they have to be decoded.
                    frames.iter().enumerate().rev().filter_map(|(age, frame)| {
                        let frame = frame.as_ref()?;
                        (age <= copies || !frame.sent).then_some((age as u8, frame.muted, &frame.data))
                    }),
                );
                if !body.is_empty() && send(&body) {
                    frames.iter_mut().flatten().for_each(|frame| frame.sent = true);
                }
            }
        }
    }
}

/// The PC's side of Opus: decodes each frame once, in order.
#[derive(Default)]
pub struct Inbox {
    decoder: Option<Decoder>,
    /// Number of the frame that comes next.
    next: Option<u32>,
}

impl Inbox {
    /// Hands over the frames that are new.
    pub fn receive(
        &mut self,
        seq: u32,
        frames: OpusFrames,
        mut take: impl FnMut(u32, bool, Box<[f32; FRAME]>),
    ) {
        if self.decoder.is_none() {
            self.decoder = Decoder::new();
        }
        let Some(decoder) = &mut self.decoder else { return };
        for (age, muted, frame) in frames {
            let seq = seq.wrapping_sub(age.into());
            let missing = self.next.map_or(0, |next| seq.wrapping_sub(next) as i32);
            if missing < 0 {
                continue;
            }
            if missing > 0 {
                decoder.skip();
            }
            let Some(samples) = decoder.decode(frame) else { continue };
            self.next = Some(seq.wrapping_add(1));
            take(seq, muted, Box::new(samples));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Message;

    /// Ages of the frames in every packet sent.
    fn packets(outbox: &mut Outbox, seqs: std::ops::Range<u32>, rhythm: Rhythm, room: bool) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for seq in seqs {
            outbox.push(seq, Some((false, &[1000; FRAME])), rhythm, |body| {
                out.push(match Message::parse(body).unwrap() {
                    Message::Opus { seq: got, frames } => {
                        assert_eq!(got, seq);
                        frames.map(|(age, ..)| age).collect()
                    }
                    Message::Audio { seq: got, .. } => vec![(seq - got) as u8],
                    other => panic!("{other:?}"),
                });
                room
            });
        }
        out
    }

    #[test]
    fn opus_repeats_inside_the_next_packets() {
        let mut outbox = Outbox::new(true);
        assert_eq!(packets(&mut outbox, 0..3, Rhythm::Normal, true), [vec![0], vec![1, 0], vec![2, 1, 0]]);
        assert_eq!(packets(&mut outbox, 3..5, Rhythm::Normal, true), [[3, 2, 1, 0], [3, 2, 1, 0]]);
        // Nothing fits in the system's buffer: what is left behind goes later.
        packets(&mut outbox, 5..11, Rhythm::Normal, false);
        assert_eq!(
            packets(&mut outbox, 11..13, Rhythm::Normal, true),
            [vec![6, 5, 4, 3, 2, 1, 0], vec![3, 2, 1, 0]]
        );
        assert_eq!(packets(&mut outbox, 13..21, Rhythm::Slow, true), vec![[7, 6, 5, 4, 3, 2, 1, 0]; 2]);
        assert!(packets(&mut outbox, 21..40, Rhythm::Stopped, true).is_empty());
        // After a mute, only the copies still due.
        let mut sent = 0;
        for seq in 40..60 {
            outbox.push(seq, None, Rhythm::Normal, |_| {
                sent += 1;
                true
            });
        }
        assert_eq!(sent, COPIES, "what was left behind, its copies, and then silence");
    }

    #[test]
    fn pcm_repeats_only_when_there_is_room() {
        let mut outbox = Outbox::new(false);
        assert_eq!(packets(&mut outbox, 0..4, Rhythm::Normal, true), [[0], [0], [0], [2], [0], [2]]);
        assert_eq!(packets(&mut outbox, 4..6, Rhythm::Normal, false), [[0], [0]]);
        assert_eq!(packets(&mut outbox, 6..8, Rhythm::Slow, true), [[0], [0]]);
        assert!(packets(&mut outbox, 8..10, Rhythm::Stopped, true).is_empty());
    }

    #[test]
    fn each_frame_is_heard_once_and_in_order() {
        let mut outbox = Outbox::new(true);
        let mut inbox = Inbox::default();
        let mut heard = Vec::new();
        // The count goes past its end, three packets in a row are lost, one
        // comes twice and another one late.
        let first = u32::MAX - 20;
        let mut late = Vec::new();
        for i in 0..40_u32 {
            outbox.push(first.wrapping_add(i), Some((false, &[1000; FRAME])), Rhythm::Normal, |body| {
                let mut arrive = |body: &[u8]| {
                    let Some(Message::Opus { seq, frames }) = Message::parse(body) else { panic!() };
                    inbox.receive(seq, frames, |seq, _, _| heard.push(seq.wrapping_sub(first)));
                };
                match i {
                    10..13 => {}
                    25 => late = body.to_vec(),
                    26 => {
                        arrive(body);
                        arrive(body);
                        arrive(&late);
                    }
                    _ => arrive(body),
                }
                true
            });
        }
        assert_eq!(heard, (0..40).collect::<Vec<_>>());
    }

    /// Answers pings every 200 ms from `from` to `to`, each after `wait`.
    fn answers(pace: &mut Pace, from: u64, to: u64, wait: u64) -> Rhythm {
        for sent in (from..to).step_by(200) {
            pace.answer(sent, sent + wait);
            pace.rhythm(sent + wait);
        }
        pace.rhythm
    }

    #[test]
    fn the_pace_follows_the_answers() {
        let mut pace = Pace::default();
        assert_eq!((pace.rhythm(0), pace.round_trip(0)), (Rhythm::Normal, None));
        assert_eq!(answers(&mut pace, 0, 1000, 4), Rhythm::Normal);
        // A stall of the radio delays one answer, and some may be lost.
        pace.answer(1000, 1100);
        assert_eq!((pace.rhythm(1100), pace.round_trip(1100)), (Rhythm::Normal, Some(4)));
        assert_eq!(pace.rhythm(1600), Rhythm::Normal);
        // Silence.
        assert_eq!((pace.rhythm(1800), pace.round_trip(1800)), (Rhythm::Slow, Some(800)));
        assert_eq!(pace.rhythm(2600), Rhythm::Stopped);
        pace.answer(1200, 2700);
        assert_eq!(pace.rhythm(2700), Rhythm::Stopped, "an old answer does not clear it");
        assert_eq!(answers(&mut pace, 2800, 7000, 4), Rhythm::Slow, "not yet");
        assert_eq!(answers(&mut pace, 7000, 8600, 4), Rhythm::Normal);
        // Packets that wait in a queue, soon after: this time it takes longer.
        assert_eq!(answers(&mut pace, 8600, 9200, 80), Rhythm::Slow);
        assert_eq!(answers(&mut pace, 9200, 17_000, 4), Rhythm::Slow);
        assert_eq!(answers(&mut pace, 17_000, 20_000, 4), Rhythm::Normal);
        assert_eq!(answers(&mut pace, 20_000, 20_600, 400), Rhythm::Stopped);
        // Times that the PC made up do no harm.
        pace.answer(u64::MAX, 21_000);
        pace.answer(0, 21_000);
        pace.rhythm(21_000);
    }
}
