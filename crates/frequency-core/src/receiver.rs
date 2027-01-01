//! The PC's side: answers phones, decrypts, and turns frames into sound.

use crate::audio::chain::{Chain, Levels};
#[cfg(feature = "deep")]
use crate::audio::deep::Deep;
use crate::audio::jitter::{BufferMode, Playout, Stats};
use crate::audio::output::{self, OutputFeed, OutputQueue};
use crate::audio::recorder::Recorder;
use crate::audio::resample::RateConverter;
use crate::audio::voice::VoiceSettings;
use crate::crypto::{Identity, PublicKey, Responder, Session, random};
use crate::pairing::{PairingUri, TOKEN_LIFETIME, TokenStore, device_id};
use crate::protocol::{
    ByeReason, Control, MAX_PACKET, Message, Packet, PacketType, Pong, decode_pcm, handshake_packet,
};
use crate::stream::{Inbox, Median};
use crate::{FRAME, SAMPLE_RATE, net, unix_ms};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A network can stop for some seconds and come back.
const LOST_AFTER: Duration = Duration::from_secs(5);
const PENDING_LIFETIME: Duration = Duration::from_secs(5);
const MAX_PENDING: usize = 32;
/// Handshakes one address may start per second, and in a burst.
const HANDSHAKE_RATE: f64 = 10.0;
const HANDSHAKE_BURST: f64 = 20.0;
/// Below this many dBm, Wi-Fi starts to repeat and lose packets for lack of signal.
const WEAK_SIGNAL: i32 = -72;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedPhone {
    pub key: PublicKey,
    pub name: String,
    /// Milliseconds since 1970.
    pub last_seen: u64,
}

impl PairedPhone {
    pub fn id(&self) -> String {
        device_id(&self.key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Something in `snapshot` other than levels and statistics changed.
    Changed,
    Paired(PairedPhone),
    /// The list of phones changed and should be saved.
    PhonesChanged(Vec<PairedPhone>),
    RecordingFailed,
}

/// Which thread is asking for real-time priority.
pub type ThreadHook = Arc<dyn Fn() + Send + Sync>;
pub type EventHook = Arc<dyn Fn(Event) + Send + Sync>;

pub struct ReceiverConfig {
    pub identity: Identity,
    pub name: String,
    pub phones: Vec<PairedPhone>,
    pub bind: SocketAddr,
    pub on_event: EventHook,
    /// Runs at the start of the network and audio threads.
    pub on_thread_start: Option<ThreadHook>,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("the port is in use")]
    PortInUse,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Connecting,
    Connected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PhoneInfo {
    pub id: String,
    pub name: String,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub phase: Phase,
    pub phone: Option<PhoneInfo>,
    pub muted: bool,
    pub stats: Option<Stats>,
    pub latency_ms: f32,
    /// The phone says that it is too far from its router. Phones before 0.5 do not tell.
    pub weak_signal: bool,
    pub levels: Levels,
}

pub struct PairingOffer {
    pub uri: PairingUri,
    pub expires_in: Duration,
}

pub struct Receiver {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    /// What its thread starts with. Nothing once it has started.
    #[cfg(feature = "deep")]
    deep_hook: Mutex<Option<Option<ThreadHook>>>,
}

struct Shared {
    socket: UdpSocket,
    port: u16,
    identity: Identity,
    name: String,
    state: Mutex<State>,
    audio: Sender<AudioMessage>,
    report: Mutex<AudioReport>,
    on_event: EventHook,
    stop: AtomicBool,
}

#[derive(Default)]
struct State {
    phones: Vec<PairedPhone>,
    tokens: TokenStore,
    pending: Vec<Pending>,
    active: Option<Active>,
    muted: bool,
    /// The mute was set on the PC, so it outlives the connection.
    muted_here: bool,
    /// Wanted by the PC, not yet confirmed by the phone.
    mute_request: Option<bool>,
    rates: HashMap<IpAddr, (f64, Instant)>,
    events: Vec<Event>,
}

/// A handshake was answered, but the phone has not proved itself yet.
struct Pending {
    session: Session,
    remote: PublicKey,
    name: String,
    token: Option<[u8; 32]>,
    request: Vec<u8>,
    answer: Vec<u8>,
    since: Instant,
}

struct Active {
    session: Session,
    phone: PhoneInfo,
    address: SocketAddr,
    heard: Instant,
    rtt: Median,
    signal: Option<i32>,
    inbox: Inbox,
}

#[derive(Default)]
struct AudioReport {
    levels: Levels,
    stats: Stats,
    device_ms: f32,
    added_ms: f32,
    underruns: u32,
}

enum AudioMessage {
    Frame {
        seq: u32,
        muted: bool,
        samples: Box<[f32; FRAME]>,
        at: Instant,
    },
    Stream(bool),
    Mode(BufferMode),
    Gain(f32),
    NoiseSuppression(bool),
    Studio(bool),
    #[cfg(feature = "deep")]
    Deep(Box<Deep>),
    Voice(VoiceSettings),
    Muted(bool),
    Output(Option<OutputQueue>),
    Record(Recorder),
    StopRecording(Sender<Option<Recorder>>),
}

impl Receiver {
    pub fn start(config: ReceiverConfig) -> Result<Self, StartError> {
        let socket = UdpSocket::bind(config.bind).map_err(|e| match e.kind() {
            // Windows answers "access denied" when the other owner is exclusive.
            io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied => StartError::PortInUse,
            _ => StartError::Io(e),
        })?;
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        let options = socket2::SockRef::from(&socket);
        let _ = options.set_recv_buffer_size(1 << 20);
        // Voice priority for the answers too, where the system allows it.
        let _ = options.set_tos_v4(0xb8);
        let (audio, messages) = mpsc::channel();
        let shared = Arc::new(Shared {
            port: socket.local_addr()?.port(),
            socket,
            identity: config.identity,
            name: config.name,
            state: Mutex::new(State { phones: config.phones, ..State::default() }),
            audio,
            report: Mutex::default(),
            on_event: config.on_event,
            stop: AtomicBool::new(false),
        });
        let hook = config.on_thread_start;
        let spawn = |name: &str, run: Box<dyn FnOnce() + Send>| {
            let hook = hook.clone();
            std::thread::Builder::new().name(name.into()).spawn(move || {
                if let Some(hook) = hook {
                    hook();
                }
                run();
            })
        };
        let mut receiver = Self {
            shared: shared.clone(),
            threads: Vec::new(),
            #[cfg(feature = "deep")]
            deep_hook: Mutex::new(Some(hook.clone())),
        };
        let network = shared.clone();
        receiver.threads.push(spawn("frequency-net", Box::new(move || network.listen()))?);
        receiver.threads.push(spawn("frequency-audio", Box::new(move || process_audio(&shared, &messages)))?);
        Ok(receiver)
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// Opens a pairing. Any previous code stops working.
    pub fn begin_pairing(&self) -> PairingOffer {
        let token = self.shared.lock().tokens.issue(Instant::now());
        let uri = PairingUri {
            key: self.shared.identity.public,
            token,
            hosts: net::local_addresses(),
            port: self.shared.port,
            name: self.shared.name.clone(),
        };
        PairingOffer { uri, expires_in: TOKEN_LIFETIME }
    }

    pub fn cancel_pairing(&self) {
        let mut state = self.shared.lock();
        state.tokens.clear();
        state.pending.retain(|p| p.token.is_none());
    }

    pub fn set_muted(&self, muted: bool) {
        {
            let mut state = self.shared.lock();
            state.muted = muted;
            state.muted_here = muted;
            if state.active.is_some() {
                state.mute_request = Some(muted);
                self.shared.send(&mut state, &Message::Control(Control { muted }));
            }
            state.events.push(Event::Changed);
        }
        self.shared.tell_audio(AudioMessage::Muted(muted));
        self.shared.emit();
    }

    /// Ends the connection; the phone stays disconnected until its owner acts.
    pub fn disconnect(&self) {
        self.shared.end_session(ByeReason::User);
        self.shared.emit();
    }

    /// Says goodbye because the program is closing; the phone will keep trying,
    /// so from now on nobody answers it.
    pub fn shut_down(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.end_session(ByeReason::Shutdown);
    }

    /// Returns false when there is no such phone.
    pub fn forget(&self, id: &str) -> bool {
        let connected = {
            let mut state = self.shared.lock();
            let before = state.phones.len();
            state.phones.retain(|p| p.id() != id);
            if state.phones.len() == before {
                return false;
            }
            state.pending.retain(|p| device_id(&p.remote) != id);
            let phones = state.phones.clone();
            state.events.extend([Event::PhonesChanged(phones), Event::Changed]);
            state.active.as_ref().is_some_and(|a| a.phone.id == id)
        };
        if connected {
            self.shared.end_session(ByeReason::Forgotten);
        }
        self.shared.emit();
        true
    }

    pub fn phones(&self) -> Vec<PairedPhone> {
        self.shared.lock().phones.clone()
    }

    pub fn set_gain_db(&self, db: f32) {
        self.shared.tell_audio(AudioMessage::Gain(db));
    }

    pub fn set_noise_suppression(&self, on: bool) {
        self.shared.tell_audio(AudioMessage::NoiseSuppression(on));
        #[cfg(feature = "deep")]
        if on {
            self.load_deep();
        }
    }

    /// Loads the better filter the first time it is needed.
    #[cfg(feature = "deep")]
    fn load_deep(&self) {
        let Some(hook) = self.deep_hook.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        // Not all of `shared`, which would keep the port taken while it loads.
        let audio = self.shared.audio.clone();
        // Without that thread, RNNoise goes on.
        let _ = std::thread::Builder::new().name("frequency-noise".into()).spawn(move || {
            if let Some(hook) = hook {
                hook();
            }
            Deep::serve(|deep| {
                let _ = audio.send(AudioMessage::Deep(Box::new(deep)));
            });
        });
    }

    /// Evens the volume and gives the voice the sound of a studio.
    pub fn set_studio(&self, on: bool) {
        self.shared.tell_audio(AudioMessage::Studio(on));
    }

    pub fn set_voice(&self, settings: VoiceSettings) {
        self.shared.tell_audio(AudioMessage::Voice(settings));
    }

    pub fn set_buffer(&self, mode: BufferMode) {
        self.shared.tell_audio(AudioMessage::Mode(mode));
    }

    /// Creates the queue for a sound device with this sample rate. It replaces
    /// the previous one. Dropping the feed closes it.
    pub fn open_output(&self, rate: u32) -> OutputFeed {
        let (queue, feed) = output::output(rate);
        self.shared.tell_audio(AudioMessage::Output(Some(queue)));
        feed
    }

    pub fn close_output(&self) {
        self.shared.tell_audio(AudioMessage::Output(None));
    }

    pub fn start_recording(&self, path: &Path) -> Result<(), hound::Error> {
        let recorder = Recorder::start(path)?;
        self.shared.tell_audio(AudioMessage::Record(recorder));
        Ok(())
    }

    /// `None` when nothing was being recorded.
    pub fn stop_recording(&self) -> Option<Result<PathBuf, hound::Error>> {
        let (reply, answer) = mpsc::channel();
        self.shared.tell_audio(AudioMessage::StopRecording(reply));
        let recorder = answer.recv_timeout(Duration::from_secs(2)).ok()??;
        Some(recorder.stop())
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.shared.lock();
        let report = self.shared.report.lock().unwrap_or_else(|e| e.into_inner());
        let connected = state.active.is_some();
        let rtt = state.active.as_ref().and_then(|a| a.rtt.get()).unwrap_or(0) as f32;
        Snapshot {
            phase: match () {
                () if connected => Phase::Connected,
                () if !state.pending.is_empty() => Phase::Connecting,
                () => Phase::Waiting,
            },
            phone: state.active.as_ref().map(|a| a.phone.clone()).or_else(|| {
                // While connecting, only names we already know.
                let phone =
                    state.pending.iter().find_map(|w| state.phones.iter().find(|p| p.key == w.remote))?;
                Some(PhoneInfo { id: phone.id(), name: phone.name.clone(), battery: None })
            }),
            muted: state.muted,
            stats: connected.then_some(report.stats),
            // Frame being filled, trip, buffer, voice changer and the device's own block.
            latency_ms: 10.0 + rtt / 2.0 + report.stats.buffered_ms + report.added_ms + report.device_ms,
            weak_signal: state.active.as_ref().is_some_and(|a| a.signal.is_some_and(|dbm| dbm < WEAK_SIGNAL)),
            levels: report.levels,
        }
    }

    /// Times the device ran out of audio since it was opened.
    pub fn underruns(&self) -> u32 {
        self.shared.report.lock().unwrap_or_else(|e| e.into_inner()).underruns
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.shared.end_session(ByeReason::Shutdown);
        self.shared.stop.store(true, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell_audio(&self, message: AudioMessage) {
        let _ = self.audio.send(message);
    }

    /// Reports queued events. Never called with the lock held, so that handlers
    /// may call back.
    fn emit(&self) {
        let events = std::mem::take(&mut self.lock().events);
        for event in events {
            (self.on_event)(event);
        }
    }

    fn send(&self, state: &mut State, message: &Message) {
        if let Some(active) = &mut state.active {
            let mut packet = [0; MAX_PACKET];
            if let Some(len) = active.session.seal_message(message, &mut packet) {
                let _ = self.socket.send_to(&packet[..len], active.address);
            }
        }
    }

    fn end_session(&self, reason: ByeReason) {
        let mut state = self.lock();
        if state.active.is_none() {
            return;
        }
        // Three times, since nobody confirms it.
        for _ in 0..3 {
            self.send(&mut state, &Message::Bye(reason));
        }
        self.drop_active(&mut state);
    }

    fn drop_active(&self, state: &mut State) {
        state.active = None;
        state.mute_request = None;
        if !state.muted_here {
            state.muted = false;
        }
        state.events.push(Event::Changed);
        self.tell_audio(AudioMessage::Stream(false));
        self.tell_audio(AudioMessage::Muted(state.muted));
    }

    fn listen(&self) {
        let mut buffer = [0; MAX_PACKET + 1];
        while !self.stop.load(Ordering::Relaxed) {
            // Windows reports an unreachable earlier destination as an error
            // here; every error is safe to skip.
            match self.socket.recv_from(&mut buffer) {
                Ok((len, from)) => self.receive(&buffer[..len], from),
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
            self.clean_up();
            self.emit();
        }
    }

    fn clean_up(&self) {
        let now = Instant::now();
        let mut state = self.lock();
        let before = state.pending.len();
        state.pending.retain(|p| now.duration_since(p.since) < PENDING_LIFETIME);
        if state.pending.len() != before {
            state.events.push(Event::Changed);
        }
        if state.active.as_ref().is_some_and(|a| now.duration_since(a.heard) > LOST_AFTER) {
            self.drop_active(&mut state);
        }
    }

    fn receive(&self, bytes: &[u8], from: SocketAddr) {
        // Not every system has a firewall that keeps the internet out.
        if !matches!(from.ip(), IpAddr::V4(ip) if net::is_lan(ip)) {
            return;
        }
        let at = Instant::now();
        match Packet::parse(bytes) {
            Some(Packet::Data { session, nonce, ciphertext }) => {
                self.receive_data(session, nonce, ciphertext, from, at)
            }
            Some(Packet::Handshake(PacketType::PairInit, message)) => self.answer(true, message, from, at),
            Some(Packet::Handshake(PacketType::HelloInit, message)) => self.answer(false, message, from, at),
            _ => {}
        }
    }

    fn answer(&self, pairing: bool, message: &[u8], from: SocketAddr, now: Instant) {
        let mut state = self.lock();
        if !state.allow_handshake(from.ip(), now) {
            return;
        }
        // The phone repeats itself, and so may an attacker: same answer.
        if let Some(known) = state.pending.iter().find(|p| p.request == message) {
            let _ = self.socket.send_to(&known.answer, from);
            return;
        }
        let Some(responder) = Responder::read(&self.identity, pairing, message) else { return };
        let remote = responder.remote;
        let name = responder.hello.name.clone();
        let token = if pairing {
            state.tokens.current(now).copied()
        } else if state.phones.iter().any(|p| p.key == remote) {
            None
        } else {
            return;
        };
        let session = loop {
            let id = u32::from_le_bytes(random());
            let taken = state.pending.iter().any(|p| p.session.local_id == id)
                || state.active.as_ref().is_some_and(|a| a.session.local_id == id);
            if !taken {
                break id;
            }
        };
        // With no code open, answer with a random token. The phone cannot read
        // it, which tells it that its code is old rather than the PC absent.
        let expired = pairing && token.is_none();
        let psk = if expired { Some(random()) } else { token };
        let Ok((answer, session)) = responder.answer(psk.as_ref(), &self.name, session) else { return };
        let kind = if pairing { PacketType::PairResp } else { PacketType::HelloResp };
        let answer = handshake_packet(kind, &answer);
        let _ = self.socket.send_to(&answer, from);
        if expired {
            return;
        }
        if state.pending.len() == MAX_PENDING {
            state.pending.remove(0);
        }
        state.pending.push(Pending {
            session,
            remote,
            name,
            token,
            request: message.to_vec(),
            answer,
            since: now,
        });
        state.events.push(Event::Changed);
    }

    fn receive_data(&self, session: u32, nonce: u64, ciphertext: &[u8], from: SocketAddr, at: Instant) {
        let mut plain = [0; MAX_PACKET];
        let mut state = self.lock();
        let state = &mut *state;
        let plain = match &mut state.active {
            Some(active) if active.session.local_id == session => {
                let Some(plain) = active.session.open(nonce, ciphertext, &mut plain) else { return };
                active.heard = at;
                // Follows the phone when its address changes.
                active.address = from;
                plain
            }
            _ => {
                let Some(index) = state.pending.iter().position(|p| p.session.local_id == session) else {
                    return;
                };
                let Some(plain) = state.pending[index].session.open(nonce, ciphertext, &mut plain) else {
                    return;
                };
                let pending = state.pending.remove(index);
                if !self.activate(state, pending, from, at) {
                    return;
                }
                plain
            }
        };
        match Message::parse(plain) {
            Some(Message::Audio { seq, muted, pcm }) => {
                let samples = Box::new(decode_pcm(pcm));
                self.tell_audio(AudioMessage::Frame { seq, muted, samples, at });
            }
            Some(Message::Opus { seq, frames }) => {
                if let Some(active) = &mut state.active {
                    active.inbox.receive(seq, frames, |seq, muted, samples| {
                        self.tell_audio(AudioMessage::Frame { seq, muted, samples, at });
                    });
                }
            }
            Some(Message::Ping(ping)) => {
                if state.mute_request == Some(ping.muted) {
                    state.mute_request = None;
                }
                if state.mute_request.is_none() && state.muted != ping.muted {
                    state.muted = ping.muted;
                    state.muted_here = false;
                    state.events.push(Event::Changed);
                    self.tell_audio(AudioMessage::Muted(ping.muted));
                }
                if let Some(active) = &mut state.active {
                    if let Some(rtt) = ping.rtt {
                        active.rtt.add(rtt.min(5000));
                    }
                    active.signal = ping.signal;
                    let battery = ping.battery.map(|b| b.min(100));
                    if active.phone.battery != battery {
                        active.phone.battery = battery;
                        state.events.push(Event::Changed);
                    }
                }
                let (level_db, loss) = {
                    let report = self.report.lock().unwrap_or_else(|e| e.into_inner());
                    (report.levels.peak_db, Some(report.stats.loss_pct))
                };
                let pong = Pong { t: ping.t, mute_request: state.mute_request, level_db, loss };
                self.send(state, &Message::Pong(pong));
            }
            Some(Message::Bye(_)) => self.drop_active(state),
            Some(Message::Pong(_) | Message::Control(_)) | None => {}
        }
    }

    /// The phone's first valid packet: now it is known to be the real one.
    fn activate(&self, state: &mut State, pending: Pending, address: SocketAddr, now: Instant) -> bool {
        let paired = pending.token.is_some();
        if let Some(token) = pending.token {
            if !state.tokens.consume(&token, now) {
                return false;
            }
        } else if !state.phones.iter().any(|p| p.key == pending.remote) {
            return false;
        }
        let phone = PairedPhone { key: pending.remote, name: pending.name.clone(), last_seen: unix_ms() };
        match state.phones.iter_mut().find(|p| p.key == phone.key) {
            Some(known) => *known = phone.clone(),
            None => state.phones.push(phone.clone()),
        }
        state.pending.retain(|p| p.remote != pending.remote && p.token.is_none());

        let info = PhoneInfo { id: phone.id(), name: phone.name.clone(), battery: None };
        if state.active.as_ref().is_some_and(|old| old.phone.id != info.id) {
            for _ in 0..3 {
                self.send(state, &Message::Bye(ByeReason::Replaced));
            }
        }
        state.active = Some(Active {
            session: pending.session,
            phone: info,
            address,
            heard: now,
            rtt: Median::default(),
            signal: None,
            inbox: Inbox::default(),
        });
        state.mute_request = state.muted_here.then_some(true);
        self.tell_audio(AudioMessage::Stream(true));
        state.events.push(Event::PhonesChanged(state.phones.clone()));
        if paired {
            state.events.push(Event::Paired(phone));
        }
        state.events.push(Event::Changed);
        true
    }
}

impl State {
    fn allow_handshake(&mut self, ip: IpAddr, now: Instant) -> bool {
        if self.rates.len() > 256 {
            self.rates.retain(|_, (_, last)| now.duration_since(*last) < Duration::from_secs(10));
            if self.rates.len() > 256 {
                return false;
            }
        }
        let (left, last) = self.rates.entry(ip).or_insert((HANDSHAKE_BURST, now));
        *left = (*left + now.duration_since(*last).as_secs_f64() * HANDSHAKE_RATE).min(HANDSHAKE_BURST);
        *last = now;
        if *left < 1.0 {
            return false;
        }
        *left -= 1.0;
        true
    }
}

/// Stands in for a sound device, so levels and recording work without one.
struct FreeRunning {
    start: Instant,
    made: u64,
}

impl FreeRunning {
    fn lead(&self, at: Instant) -> f64 {
        let elapsed = at.saturating_duration_since(self.start).as_secs_f64();
        self.made as f64 - elapsed * f64::from(SAMPLE_RATE)
    }
}

/// Body of the audio thread.
fn process_audio(shared: &Shared, messages: &mpsc::Receiver<AudioMessage>) {
    let mut playout = Playout::default();
    let mut chain = Chain::default();
    let mut queue: Option<OutputQueue> = None;
    let mut converter: Option<RateConverter> = None;
    let mut converted = Vec::with_capacity(4096);
    let mut free = FreeRunning { start: Instant::now(), made: 0 };
    let mut recorder: Option<Recorder> = None;
    let mut streaming = false;
    let mut last_report = Instant::now();
    let mut block = [0.0; FRAME];

    while !shared.stop.load(Ordering::Relaxed) {
        if let Some(queue) = &mut queue {
            let before = queue.underruns();
            queue.update();
            if queue.underruns() != before {
                // The gap made everything later; take that delay back.
                playout.output_changed();
            }
        }
        if queue.as_ref().is_some_and(OutputQueue::is_closed) {
            queue = None;
            free = FreeRunning { start: Instant::now(), made: 0 };
        }
        loop {
            match messages.try_recv() {
                Ok(AudioMessage::Frame { seq, muted, samples, at }) => {
                    let lead = queue.as_ref().map_or_else(|| free.lead(at), |q| q.lead(at));
                    playout.push(seq, muted, &samples, lead);
                }
                Ok(AudioMessage::Stream(on)) => {
                    playout.reset();
                    streaming = on;
                    if queue.is_none() {
                        free = FreeRunning { start: Instant::now(), made: 0 };
                    }
                }
                Ok(AudioMessage::Mode(mode)) => playout.set_mode(mode),
                Ok(AudioMessage::Gain(db)) => chain.set_gain_db(db),
                Ok(AudioMessage::NoiseSuppression(on)) => chain.set_noise_suppression(on),
                #[cfg(feature = "deep")]
                Ok(AudioMessage::Deep(deep)) => chain.set_deep(deep),
                Ok(AudioMessage::Studio(on)) => chain.set_studio(on),
                Ok(AudioMessage::Voice(settings)) => chain.set_voice(settings),
                Ok(AudioMessage::Muted(muted)) => chain.set_muted(muted),
                Ok(AudioMessage::Output(new)) => {
                    converter = new.as_ref().and_then(|q| RateConverter::new(SAMPLE_RATE, q.rate));
                    queue = new;
                    playout.output_changed();
                    free = FreeRunning { start: Instant::now(), made: 0 };
                }
                Ok(AudioMessage::Record(new)) => recorder = Some(new),
                Ok(AudioMessage::StopRecording(reply)) => {
                    let _ = reply.send(recorder.take());
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        let active = streaming || queue.is_some();
        if free.lead(Instant::now()) < -f64::from(SAMPLE_RATE) {
            free = FreeRunning { start: Instant::now(), made: 0 };
        }
        // At most 200 ms per turn, in case the clock jumps after a sleep.
        for _ in 0..80 {
            let now = Instant::now();
            let lead = match &queue {
                Some(queue) if queue.wants_more() => queue.lead(now),
                None if active && free.lead(now) < 14.0 * 48.0 => free.lead(now),
                _ => break,
            };
            let block = &mut block[..chain.block_size()];
            playout.render(block, lead);
            chain.process(block);
            if let Some(active) = &recorder
                && !active.add(block)
            {
                recorder = None;
                (shared.on_event)(Event::RecordingFailed);
            }
            match (&mut queue, &mut converter) {
                (Some(queue), None) => queue.push(block),
                (Some(queue), Some(converter)) => {
                    converted.clear();
                    converter.process(block, &mut converted);
                    queue.push(&converted);
                }
                (None, _) => free.made += block.len() as u64,
            }
        }

        if last_report.elapsed() >= Duration::from_millis(50) {
            last_report = Instant::now();
            let mut report = shared.report.lock().unwrap_or_else(|e| e.into_inner());
            report.levels = if active { chain.meter.take() } else { Levels::default() };
            report.stats = playout.stats();
            report.device_ms = queue.as_ref().map_or(0.0, OutputQueue::block_ms);
            report.added_ms = chain.delay_ms();
            report.underruns = queue.as_ref().map_or(0, OutputQueue::underruns);
        }
        // Rust uses high-resolution timers here, unlike waiting on a channel.
        std::thread::sleep(Duration::from_millis(if active { 2 } else { 20 }));
    }
}

/// Address to listen on for phones.
pub fn default_bind(port: u16) -> SocketAddr {
    (Ipv4Addr::UNSPECIFIED, port).into()
}
