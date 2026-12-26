//! The phone's side: finds the PC, keeps the connection and sends audio.

use crate::audio::to_db;
use crate::crypto::{Identity, Initiator, PublicKey, Session};
use crate::pairing::{PairingUri, device_id};
use crate::protocol::{ByeReason, MAX_PACKET, Message, Packet, PacketType, Ping, handshake_packet};
use crate::{DEFAULT_PORT, FRAME, net};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI16, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const LOST_AFTER: Duration = Duration::from_secs(3);
const PING_EVERY: Duration = Duration::from_millis(500);
/// Total time a pairing may take before giving up.
const PAIR_TIMEOUT: Duration = Duration::from_secs(8);
/// The same first message is repeated at these times...
const REPEATS_MS: [u64; 5] = [0, 150, 400, 800, 1400];
/// ...and a new attempt starts after this long, growing to the second value.
const ATTEMPT: Duration = Duration::from_millis(2000);
const MAX_WAIT: Duration = Duration::from_secs(5);
/// Frames sent after muting, the first one fading out.
const MUTE_FRAMES: u8 = 3;
/// Every frame is sent again this many frames later, in case the first was lost.
/// Wi-Fi loses packets in bursts, so not right away; the PC's buffer covers it.
const REPEAT_AFTER: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPc {
    pub key: PublicKey,
    /// Where it was last time.
    pub address: Option<SocketAddr>,
}

pub enum Target {
    Pair(PairingUri),
    Known(KnownPc),
}

pub struct SenderConfig {
    pub identity: Identity,
    pub name: String,
    pub target: Target,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SenderEvent {
    Connecting,
    Connected {
        id: String,
        key: PublicKey,
        name: String,
        address: SocketAddr,
    },
    /// The PC stopped answering; new attempts are under way.
    Reconnecting,
    /// Muted from the PC or from here.
    Muted(bool),
    /// Nothing more will happen; the sender can be dropped.
    Ended(End),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Someone disconnected on the PC, or another phone took over.
    ByPc,
    /// The PC deleted this phone.
    Forgotten,
    /// The PC answered, but the code is no longer valid.
    PairingExpired,
    /// No answer from the PC.
    PairingFailed,
    Internal,
}

pub struct Sender {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Shared {
    link: Mutex<Option<Link>>,
    events: Mutex<Vec<SenderEvent>>,
    wake: Condvar,
    muted: AtomicBool,
    /// Percent, or -1 when unknown.
    battery: AtomicI16,
    /// Milliseconds, or `u32::MAX` when unknown.
    rtt: AtomicU32,
    network_changed: AtomicBool,
    ping_now: AtomicBool,
    stop: AtomicBool,
}

/// An established connection.
struct Link {
    session: Session,
    socket: Arc<UdpSocket>,
    address: SocketAddr,
    seq: u32,
    /// Frames still to send after a mute.
    fading: u8,
    /// The last frames sent, to repeat them.
    sent: [Option<Sent>; REPEAT_AFTER],
}

#[derive(Clone, Copy)]
struct Sent {
    seq: u32,
    muted: bool,
    samples: [i16; FRAME],
}

impl Link {
    fn send(&mut self, message: &Message) {
        let mut packet = [0; MAX_PACKET];
        if let Some(len) = self.session.seal_message(message, &mut packet) {
            let _ = self.socket.send_to(&packet[..len], self.address);
        }
    }

    fn send_audio(&mut self, frame: &Sent) {
        let mut packet = [0; MAX_PACKET];
        if let Some(len) = self.session.seal_audio(frame.seq, frame.muted, &frame.samples, &mut packet) {
            let _ = self.socket.send_to(&packet[..len], self.address);
        }
    }

    /// Sends a frame, or nothing new, and repeats the one that is due.
    fn stream(&mut self, frame: Option<Sent>) {
        if let Some(frame) = &frame {
            self.send_audio(frame);
        }
        if let Some(due) = self.sent[0] {
            self.send_audio(&due);
        }
        self.sent.rotate_left(1);
        self.sent[REPEAT_AFTER - 1] = frame;
    }
}

impl Sender {
    pub fn start(config: SenderConfig) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            link: Mutex::default(),
            events: Mutex::default(),
            wake: Condvar::new(),
            muted: AtomicBool::new(config.muted),
            battery: AtomicI16::new(-1),
            rtt: AtomicU32::new(u32::MAX),
            network_changed: AtomicBool::new(false),
            ping_now: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let worker = shared.clone();
        let thread =
            std::thread::Builder::new().name("frequency-net".into()).spawn(move || worker.run(&config))?;
        Ok(Self { shared, thread: Some(thread) })
    }

    /// Sends 10 ms of microphone audio from the capture thread, with no queue in
    /// between and no allocation. Returns its peak in dBFS, for the meter.
    pub fn push_frame(&self, samples: &[i16; FRAME]) -> f32 {
        let muted = self.shared.muted.load(Ordering::Relaxed);
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        if let Some(link) = &mut *self.shared.link() {
            let seq = link.seq;
            // The count follows the microphone's clock even while muted.
            link.seq = seq.wrapping_add(1);
            let frame = if !muted {
                link.fading = MUTE_FRAMES;
                Some(Sent { seq, muted: false, samples: *samples })
            } else if link.fading > 0 {
                let mut faded = [0; FRAME];
                if link.fading == MUTE_FRAMES {
                    for (i, (out, sample)) in faded.iter_mut().zip(samples).enumerate() {
                        *out = (i32::from(*sample) * (FRAME - i) as i32 / FRAME as i32) as i16;
                    }
                }
                link.fading -= 1;
                Some(Sent { seq, muted: true, samples: faded })
            } else {
                None
            };
            link.stream(frame);
        }
        if muted { -100.0 } else { to_db(f32::from(peak) / 32768.0) }
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.set_muted(muted);
    }

    pub fn muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    pub fn set_battery(&self, percent: Option<u8>) {
        self.shared.battery.store(percent.map_or(-1, i16::from), Ordering::Relaxed);
    }

    pub fn rtt_ms(&self) -> Option<u32> {
        Some(self.shared.rtt.load(Ordering::Relaxed)).filter(|r| *r != u32::MAX)
    }

    /// The phone joined another network: look for the PC again right away.
    pub fn network_changed(&self) {
        self.shared.network_changed.store(true, Ordering::Relaxed);
    }

    /// Waits for the next event, up to `timeout`.
    pub fn next_event(&self, timeout: Duration) -> Option<SenderEvent> {
        let events = self.shared.events.lock().unwrap_or_else(|e| e.into_inner());
        let (mut events, _) = self
            .shared
            .wake
            .wait_timeout_while(events, timeout, |e| e.is_empty())
            .unwrap_or_else(|e| e.into_inner());
        (!events.is_empty()).then(|| events.remove(0))
    }

    /// Says goodbye and stops. Dropping does the same and waits for the thread.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(mut link) = self.shared.link().take() {
            for _ in 0..3 {
                link.send(&Message::Bye(ByeReason::User));
            }
        }
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum Attempt {
    Connected(KnownPc),
    NoAnswer,
    /// Something answered, but not to our token.
    Refused,
}

impl Shared {
    fn link(&self) -> MutexGuard<'_, Option<Link>> {
        self.link.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn event(&self, event: SenderEvent) {
        self.events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
        self.wake.notify_all();
    }

    fn set_muted(&self, muted: bool) {
        if self.muted.swap(muted, Ordering::Relaxed) != muted {
            self.ping_now.store(true, Ordering::Relaxed);
            self.event(SenderEvent::Muted(muted));
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn run(&self, config: &SenderConfig) {
        self.event(SenderEvent::Connecting);
        let mut known = match &config.target {
            Target::Known(pc) => pc.clone(),
            Target::Pair(code) => {
                let start = Instant::now();
                let mut refused = false;
                loop {
                    match self.attempt(config, code.key, Some(code), None) {
                        Ok(Attempt::Connected(pc)) => break pc,
                        Ok(Attempt::Refused) => refused = true,
                        Ok(Attempt::NoAnswer) | Err(_) => {}
                    }
                    if self.stopped() {
                        return;
                    }
                    if refused || start.elapsed() > PAIR_TIMEOUT {
                        let end = if refused { End::PairingExpired } else { End::PairingFailed };
                        return self.event(SenderEvent::Ended(end));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        let mut wait = Duration::ZERO;
        while !self.stopped() {
            if self.link().is_some() {
                wait = Duration::ZERO;
                let end = self.keep_alive(&mut known);
                *self.link() = None;
                self.rtt.store(u32::MAX, Ordering::Relaxed);
                if let Some(end) = end {
                    return self.event(SenderEvent::Ended(end));
                }
                if self.stopped() {
                    return;
                }
                self.event(SenderEvent::Reconnecting);
            }
            match self.attempt(config, known.key, None, known.address) {
                Ok(Attempt::Connected(pc)) => known = pc,
                _ => {
                    self.rest(wait);
                    wait = (wait + Duration::from_millis(500)).min(MAX_WAIT);
                }
            }
        }
    }

    /// Sleeps, unless there is news.
    fn rest(&self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end && !self.stopped() && !self.network_changed.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// One handshake: a message, repeated a few times to every likely address.
    fn attempt(
        &self,
        config: &SenderConfig,
        key: PublicKey,
        code: Option<&PairingUri>,
        last: Option<SocketAddr>,
    ) -> io::Result<Attempt> {
        self.network_changed.store(false, Ordering::Relaxed);
        let port = code.map_or(last.map_or(DEFAULT_PORT, |a| a.port()), |c| c.port);
        let mut targets: Vec<SocketAddr> = last.into_iter().collect();
        if let Some(code) = code {
            targets.extend(code.hosts.iter().map(|h| SocketAddr::from((*h, port))));
        }
        // Everything on this same machine: a test, so stay off the network.
        let local = !targets.is_empty() && targets.iter().all(|t| t.ip().is_loopback());
        if code.is_none() && !local {
            targets.extend(net::broadcast_addresses().into_iter().map(|b| SocketAddr::from((b, port))));
            targets.push((Ipv4Addr::BROADCAST, port).into());
        }
        // A new socket each time follows the phone from one network to another.
        let socket = UdpSocket::bind((if local { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED }, 0))?;
        socket.set_broadcast(true)?;
        // Voice priority on Wi-Fi (DSCP EF); not every system allows it.
        let _ = socket2::SockRef::from(&socket).set_tos_v4(0xb8);
        socket.set_read_timeout(Some(Duration::from_millis(40)))?;

        let token = code.map(|c| &c.token);
        let mut handshake =
            Initiator::new(&config.identity, &key, token, &config.name).map_err(io::Error::other)?;
        let (kind, wanted) = if code.is_some() {
            (PacketType::PairInit, PacketType::PairResp)
        } else {
            (PacketType::HelloInit, PacketType::HelloResp)
        };
        let packet = handshake_packet(kind, &handshake.message);
        let start = Instant::now();
        let mut repeats = REPEATS_MS.iter().map(|ms| Duration::from_millis(*ms)).peekable();
        let mut refused = false;
        let mut buffer = [0; MAX_PACKET + 1];
        while start.elapsed() < ATTEMPT && !self.stopped() && !self.network_changed.load(Ordering::Relaxed) {
            if repeats.next_if(|at| start.elapsed() >= *at).is_some() {
                for target in &targets {
                    let _ = socket.send_to(&packet, target);
                }
            }
            let Ok((len, from)) = socket.recv_from(&mut buffer) else { continue };
            let Some(Packet::Handshake(kind, answer)) = Packet::parse(&buffer[..len]) else { continue };
            if kind != wanted {
                continue;
            }
            let Some(hello) = handshake.read(answer) else {
                refused = true;
                continue;
            };
            let session = handshake.finish(hello.session).map_err(io::Error::other)?;
            let mut link = Link {
                session,
                socket: Arc::new(socket),
                address: from,
                seq: 0,
                fading: 0,
                sent: [None; REPEAT_AFTER],
            };
            // The first packet proves to the PC who we are.
            link.send(&Message::Ping(self.ping(0)));
            *self.link() = Some(link);
            self.event(SenderEvent::Connected { id: device_id(&key), key, name: hello.name, address: from });
            return Ok(Attempt::Connected(KnownPc { key, address: Some(from) }));
        }
        Ok(if refused { Attempt::Refused } else { Attempt::NoAnswer })
    }

    fn ping(&self, t: u64) -> Ping {
        Ping {
            t,
            muted: self.muted.load(Ordering::Relaxed),
            battery: u8::try_from(self.battery.load(Ordering::Relaxed)).ok(),
            rtt: Some(self.rtt.load(Ordering::Relaxed)).filter(|r| *r != u32::MAX),
        }
    }

    /// Runs until the connection is lost (`None`) or ended on purpose.
    fn keep_alive(&self, known: &mut KnownPc) -> Option<End> {
        let socket = self.link().as_ref()?.socket.clone();
        let start = Instant::now();
        let mut heard = Instant::now();
        let mut answered = false;
        // When the last mute asked for by the PC was confirmed.
        let mut confirmed = None;
        let mut next_ping = Instant::now();
        let mut buffer = [0; MAX_PACKET + 1];
        let mut plain = [0; MAX_PACKET];
        while !self.stopped() && !self.network_changed.load(Ordering::Relaxed) {
            let now = Instant::now();
            if now.duration_since(heard) > LOST_AFTER {
                return None;
            }
            if now >= next_ping || self.ping_now.swap(false, Ordering::Relaxed) {
                // Until the PC confirms, repeat fast in case the first was lost.
                next_ping = now + if answered { PING_EVERY } else { PING_EVERY / 5 };
                let t = start.elapsed().as_millis() as u64;
                self.link().as_mut()?.send(&Message::Ping(self.ping(t)));
            }
            let Ok((len, from)) = socket.recv_from(&mut buffer) else { continue };
            let Some(Packet::Data { session, nonce, ciphertext }) = Packet::parse(&buffer[..len]) else {
                continue;
            };
            let message = {
                let mut link = self.link();
                let link = link.as_mut()?;
                if link.session.local_id != session {
                    continue;
                }
                let Some(plain) = link.session.open(nonce, ciphertext, &mut plain) else { continue };
                link.address = from;
                known.address = Some(from);
                Message::parse(plain)
            };
            heard = Instant::now();
            answered = true;
            let request = match &message {
                // An answer to a ping older than the confirmation repeats a request already met.
                Some(Message::Pong(pong)) if Some(pong.t) > confirmed => pong.mute_request,
                Some(Message::Control(control)) => Some(control.muted),
                _ => None,
            };
            if let Some(muted) = request {
                // Confirmed before it is applied, so that a change made here right after comes later.
                let t = start.elapsed().as_millis() as u64;
                self.link().as_mut()?.send(&Message::Ping(Ping { muted, ..self.ping(t) }));
                confirmed = Some(t);
                self.set_muted(muted);
            }
            match message {
                Some(Message::Pong(pong)) => {
                    let sent = Duration::from_millis(pong.t);
                    let rtt = start.elapsed().saturating_sub(sent).as_millis().min(9999) as u32;
                    self.rtt.store(rtt, Ordering::Relaxed);
                }
                Some(Message::Bye(reason)) => match reason {
                    ByeReason::User | ByeReason::Replaced => return Some(End::ByPc),
                    ByeReason::Forgotten => return Some(End::Forgotten),
                    ByeReason::Shutdown => return None,
                },
                _ => {}
            }
        }
        None
    }
}

/// An address saved earlier, if it is still one we may contact.
pub fn parse_address(text: &str) -> Option<SocketAddr> {
    let address: SocketAddr = text.parse().ok()?;
    matches!(address.ip(), IpAddr::V4(ip) if net::is_lan(ip)).then_some(address)
}
