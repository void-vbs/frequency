//! The whole path, from the microphone to the sound device, over a simulated
//! Wi-Fi in simulated time. The network copies what was measured on a real one:
//! about once a second the phone's radio leaves the channel for 30 to 100 ms,
//! and then everything that waited comes out at once.
//!
//! cargo test -p frequency-core --test network -- --nocapture prints the numbers.

mod common;

use common::Random;
use frequency_core::FRAME;
use frequency_core::audio::jitter::{BufferMode, Playout};
use frequency_core::protocol::{AUDIO_BODY, Message, decode_pcm, encode_audio};
use frequency_core::stream::{Inbox, Outbox, Pace};

/// Headers of IP, UDP and ours, and the encryption's tag.
const HEADERS: usize = 28 + 14 + 16;
/// What Linux keeps in a Wi-Fi card's queue before it starts to drop.
const QUEUE: usize = 1000;

#[derive(Clone, Copy, Default)]
struct Network {
    /// The radio leaves once a second between these seconds.
    stalls: (f64, f64),
    /// Of every packet, after the card's own retries.
    loss: f64,
    /// Someone else takes the channel between these seconds.
    congestion: (f64, f64),
}

struct Radio {
    network: Network,
    random: Random,
    free_at: f64,
    /// When each packet that waits leaves.
    waiting: Vec<f64>,
}

impl Radio {
    fn new(network: Network, seed: u64) -> Self {
        Self { network, random: Random(seed), free_at: 0.0, waiting: Vec::new() }
    }

    /// When the radio is back, if it is away at `at`.
    fn back(&self, at: f64) -> Option<f64> {
        let second = (at / 1000.0).floor();
        if !(self.network.stalls.0..self.network.stalls.1).contains(&second) {
            return None;
        }
        let long = Random(second as u64 * 7919 + 17).nth(3) * 70.0 + 30.0;
        // Often a shorter one follows.
        let short = if second as u64 % 2 == 0 { 30.0 } else { 0.0 };
        let within = at - second * 1000.0;
        let ends = if within < long {
            long
        } else if (150.0..150.0 + short).contains(&within) {
            150.0 + short
        } else {
            return None;
        };
        Some(second * 1000.0 + ends)
    }

    /// Takes a packet and returns when it arrives, if it does.
    fn carry(&mut self, now: f64, bytes: usize) -> Option<f64> {
        self.waiting.retain(|leaves| *leaves > now);
        if self.waiting.len() >= QUEUE {
            return None;
        }
        let mut start = self.free_at.max(now);
        if let Some(back) = self.back(start) {
            start = back;
        }
        // Getting the channel and being confirmed costs the same for any size.
        let (from, to) = self.network.congestion;
        let busy = (from * 1000.0..to * 1000.0).contains(&start);
        let (turn, bits_per_ms) = if busy { (12.0, 6_000.0) } else { (0.4, 40_000.0) };
        self.free_at = start + turn + bytes as f64 * 8.0 / bits_per_ms;
        self.waiting.push(self.free_at);
        (self.random.next() >= self.network.loss).then_some(self.free_at + 1.0)
    }
}

trait Phone {
    fn frame(&mut self, seq: u32, samples: &[i16; FRAME], now: u64, send: &mut dyn FnMut(&[u8]));
    fn answer(&mut self, _sent: u64, _now: u64) {}
    fn ping_every(&self) -> u64 {
        200
    }
}

/// Up to 0.4: every frame twice, 20 ms apart, whatever happens.
#[derive(Default)]
struct OldPhone {
    sent: [Option<[u8; AUDIO_BODY]>; 2],
}

impl Phone for OldPhone {
    fn frame(&mut self, seq: u32, samples: &[i16; FRAME], _: u64, send: &mut dyn FnMut(&[u8])) {
        let mut body = [0; AUDIO_BODY];
        encode_audio(&mut body, seq, false, samples);
        send(&body);
        if let Some(repeat) = self.sent[0] {
            send(&repeat);
        }
        self.sent = [self.sent[1], Some(body)];
    }

    fn ping_every(&self) -> u64 {
        500
    }
}

struct NewPhone(Outbox, Pace);

impl NewPhone {
    /// Without Opus when the PC is from before it.
    fn new(opus: bool) -> Box<Self> {
        Box::new(Self(Outbox::new(opus), Pace::default()))
    }
}

impl Phone for NewPhone {
    fn frame(&mut self, seq: u32, samples: &[i16; FRAME], now: u64, send: &mut dyn FnMut(&[u8])) {
        let rhythm = self.1.rhythm(now);
        // Some Wi-Fi drivers hide how much is waiting, so this never says "full".
        self.0.push(seq, Some((false, samples)), rhythm, |body| {
            send(body);
            true
        });
    }

    fn answer(&mut self, sent: u64, now: u64) {
        self.1.answer(sent, now);
    }
}

#[derive(Debug, Default)]
struct Report {
    /// How many so far, once a second.
    gaps: Vec<u32>,
    /// Audio that was made up or skipped.
    lost_pct: f64,
    /// Time in the PC's buffer, once a second.
    buffered: Vec<f64>,
    worst_round_trip: u32,
    /// Between two answers to the phone's pings.
    longest_silence: u32,
    packets_per_s: f64,
    kbit_per_s: f64,
}

enum Arrival {
    Packet(Vec<u8>),
    Ping(u64),
    Pong(u64),
}

fn simulate(mut phone: Box<dyn Phone>, network: Network, seconds: u32, mode: BufferMode) -> Report {
    let mut up = Radio::new(network, 1234);
    let mut down = Random(77);
    let mut playout = Playout::new(mode);
    let mut inbox = Inbox::default();
    let mut arrivals: Vec<(f64, Arrival)> = Vec::new();
    let mut report = Report::default();
    let (mut packets, mut bytes) = (0, 0);
    let (mut rendered, mut played) = (0_usize, 0_usize);
    let (mut next_ping, mut heard) = (0, 0);
    for now in 0..u64::from(seconds) * 1000 {
        let at = now as f64;
        // The phone.
        let mut send = |body: &[u8], arrival: Arrival| {
            packets += 1;
            bytes += body.len() + HEADERS;
            if let Some(when) = up.carry(at, body.len() + HEADERS) {
                arrivals.push((when, arrival));
            }
        };
        if now % 10 == 9 {
            let seq = (now / 10) as u32;
            let samples = std::array::from_fn(|i| {
                let t = (seq as usize * FRAME + i) as f64 / 48_000.0;
                (8000.0 * (t * 220.0 * std::f64::consts::TAU).sin()) as i16
            });
            phone.frame(seq, &samples, now, &mut |body| send(body, Arrival::Packet(body.to_vec())));
        }
        if now >= next_ping {
            next_ping = now + phone.ping_every();
            send(&[0; 60], Arrival::Ping(now));
        }
        // The network, and the PC's answers.
        let mut due: Vec<(f64, Arrival)> = Vec::new();
        for i in (0..arrivals.len()).rev() {
            if arrivals[i].0 <= at {
                due.push(arrivals.swap_remove(i));
            }
        }
        due.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The device asks every 10 ms, our thread wakes up every 2 ms.
        let last_callback = (now / 10 * 10) as f64;
        if now % 10 == 0 && rendered >= played + FRAME {
            played += FRAME;
        }
        for (when, arrival) in due {
            match arrival {
                Arrival::Packet(body) => {
                    let lead = (rendered - played) as f64 - (when - last_callback) * 48.0;
                    match Message::parse(&body) {
                        Some(Message::Audio { seq, muted, pcm }) => {
                            playout.push(seq, muted, &decode_pcm(pcm), lead);
                        }
                        Some(Message::Opus { seq, frames }) => {
                            inbox.receive(seq, frames, |seq, muted, samples| {
                                playout.push(seq, muted, &samples, lead);
                            });
                        }
                        other => panic!("{other:?}"),
                    }
                }
                Arrival::Ping(sent) if down.next() >= network.loss => {
                    let arrives = up.back(at + 2.0).unwrap_or(at + 2.0);
                    arrivals.push((arrives, Arrival::Pong(sent)));
                }
                Arrival::Ping(_) => {}
                Arrival::Pong(sent) => {
                    phone.answer(sent, now);
                    report.longest_silence = report.longest_silence.max((now - heard) as u32);
                    heard = now;
                    report.worst_round_trip = report.worst_round_trip.max((now - sent) as u32);
                }
            }
        }
        while now % 2 == 0 && rendered - played < FRAME + 144 {
            let lead = (rendered - played) as f64 - (at - last_callback) * 48.0;
            let mut block = [0.0; 120];
            playout.render(&mut block, lead);
            rendered += block.len();
        }
        if now % 1000 == 999 {
            report.gaps.push(playout.damage().gaps);
            report.buffered.push(f64::from(playout.stats().buffered_ms));
        }
    }
    let damage = playout.damage();
    let seconds = f64::from(seconds);
    report.lost_pct = (f64::from(damage.made_up) * 10.0 + damage.skipped_ms) / (seconds * 10.0);
    report.packets_per_s = f64::from(packets) / seconds;
    report.kbit_per_s = bytes as f64 * 8.0 / seconds / 1000.0;
    report
}

const CALM: Network = Network { stalls: (0.0, 0.0), loss: 0.0, congestion: (0.0, 0.0) };
const STALLS: Network = Network { stalls: (0.0, f64::MAX), ..CALM };

fn run(name: &str, phone: Box<dyn Phone>, network: Network, seconds: u32) -> Report {
    let report = simulate(phone, network, seconds, BufferMode::Balanced);
    let mean = report.buffered.iter().sum::<f64>() / f64::from(seconds);
    println!(
        "  {name:<20} {:>4} gaps, {:>5.2} % lost, {mean:>3.0} ms in the buffer, {:>3.0} at the end, \
         round trip up to {:>5} ms, {:>3.0} packets/s, {:>4.0} kbit/s",
        report.gaps.last().unwrap(),
        report.lost_pct,
        report.buffered.last().unwrap(),
        report.worst_round_trip,
        report.packets_per_s,
        report.kbit_per_s,
    );
    report
}

/// The same time with the phone app of 0.3 and with this one. Both use this
/// PC's buffer; docs/ARCHITECTURE.md has the numbers of the old one.
fn compare(what: &str, network: Network, seconds: u32) -> [Report; 2] {
    println!("{what}, {seconds} s");
    [
        run("phone of 0.3", Box::new(OldPhone::default()), network, seconds),
        run("this one", NewPhone::new(true), network, seconds),
    ]
}

#[test]
fn a_calm_network_carries_much_less() {
    let [old, new] = compare("calm", CALM, 60);
    assert_eq!((new.gaps[59], new.lost_pct), (0, 0.0));
    assert!(new.packets_per_s < old.packets_per_s * 0.6);
    assert!(new.kbit_per_s < old.kbit_per_s * 0.4);
    assert!(new.buffered.iter().all(|ms| *ms < 45.0));
}

#[test]
fn lost_packets_are_not_heard() {
    let [_, new] = compare("3 % of packets lost", Network { loss: 0.03, ..CALM }, 120);
    assert!(new.gaps[119] <= 3, "{}", new.gaps[119]);
    assert!(new.buffered.iter().all(|ms| *ms < 75.0), "{:?}", new.buffered);
}

#[test]
fn a_stall_every_second_is_learned() {
    for loss in [0.0, 0.01, 0.03] {
        let network = Network { loss, ..STALLS };
        let what = format!("stalls and {} % of packets lost", loss * 100.0);
        // The phone may be older than the PC: the buffer alone has to do it.
        for report in compare(&what, network, 120) {
            assert!(report.gaps[14] <= 10, "while it learns: {}", report.gaps[14]);
            assert!(report.gaps[119] - report.gaps[14] <= 8, "{:?}", report.gaps);
            assert!(report.buffered.iter().all(|ms| *ms < 125.0), "{:?}", report.buffered);
        }
    }
}

#[test]
fn the_delay_goes_away_when_the_network_calms_down() {
    let [_, new] = compare("40 s of stalls, then calm", Network { stalls: (0.0, 40.0), ..CALM }, 160);
    assert!(new.buffered[39] > 80.0 && new.buffered[159] < 50.0, "{:?}", new.buffered);
    assert_eq!(new.gaps[40], new.gaps[159], "without being heard");
}

#[test]
fn a_choked_network_recovers_at_once() {
    let [old, new] = compare("3 s of congestion", Network { congestion: (20.0, 23.0), ..CALM }, 60);
    assert!(new.lost_pct < old.lost_pct / 3.0);
    assert_eq!(new.gaps[23], new.gaps[59], "nothing left when it is over");
    assert!(new.buffered[23..].iter().all(|ms| *ms < 110.0), "{:?}", new.buffered);

    let long = Network { congestion: (20.0, 40.0), ..CALM };
    let [old, new] = compare("20 s of congestion", long, 60);
    // How a phone could show a round trip of 10 s: the queue grows slowly, so
    // answers keep coming, each older than the one before.
    assert!(old.worst_round_trip > 9000 && old.longest_silence < 3000, "{old:?}");
    assert!(new.worst_round_trip < 1000, "{}", new.worst_round_trip);
    assert!(new.lost_pct < old.lost_pct / 8.0);

    let pcm = run("with a PC of 0.4", NewPhone::new(false), long, 60);
    assert!(pcm.worst_round_trip < old.worst_round_trip / 2);
    compare("all of it", Network { stalls: (0.0, 120.0), loss: 0.02, congestion: (30.0, 33.0) }, 120);
}
