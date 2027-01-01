//! The whole system over real UDP on this machine: a phone, a bad network and
//! a sound device that only counts samples.

mod common;

use common::{Random, largest_step, window_snrs};
use frequency_core::FRAME;
use frequency_core::crypto::{Identity, Initiator, Responder};
use frequency_core::pairing::PairingUri;
use frequency_core::protocol::{
    AUDIO_BODY, MAX_PACKET, Message, Packet, PacketType, Ping, encode_audio, handshake_packet,
};
use frequency_core::receiver::{Event, PairedPhone, Phase, Receiver, ReceiverConfig, StartError};
use frequency_core::sender::{End, KnownPc, Sender, SenderConfig, SenderEvent, Target};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

type Events = Arc<Mutex<Vec<Event>>>;

fn localhost(port: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, port).into()
}

fn receiver_at(
    identity: &Identity,
    phones: Vec<PairedPhone>,
    port: u16,
) -> Result<(Receiver, Events), StartError> {
    let events = Events::default();
    let sink = events.clone();
    let receiver = Receiver::start(ReceiverConfig {
        identity: identity.clone(),
        name: "Test PC".into(),
        phones,
        bind: localhost(port),
        on_event: Arc::new(move |event| sink.lock().unwrap().push(event)),
        on_thread_start: None,
    })?;
    Ok((receiver, events))
}

fn receiver(phones: Vec<PairedPhone>) -> (Receiver, Events, Identity) {
    let identity = Identity::generate().unwrap();
    let (receiver, events) = receiver_at(&identity, phones, 0).unwrap();
    (receiver, events, identity)
}

fn phone(identity: &Identity, target: Target) -> Sender {
    Sender::start(SenderConfig {
        identity: identity.clone(),
        name: "Test phone".into(),
        target,
        muted: false,
    })
    .unwrap()
}

fn local_code(receiver: &Receiver) -> PairingUri {
    let mut uri = receiver.begin_pairing().uri;
    uri.hosts = vec![Ipv4Addr::LOCALHOST];
    PairingUri::parse(&uri.to_string()).unwrap()
}

/// Waits for an event, ignoring others.
fn wait_event(sender: &Sender, wanted: impl Fn(&SenderEvent) -> bool) -> SenderEvent {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if let Some(event) = sender.next_event(Duration::from_millis(100))
            && wanted(&event)
        {
            return event;
        }
    }
    panic!("the event never came");
}

fn connected(event: &SenderEvent) -> bool {
    matches!(event, SenderEvent::Connected { .. })
}

fn until(what: &str, condition: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < end, "timed out: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A pair of devices that already know each other, connected.
fn connected_pair() -> (Receiver, Events, Identity, Sender, Identity) {
    let id = Identity::generate().unwrap();
    let known = PairedPhone { key: id.public, name: "Old name".into(), last_seen: 0 };
    let (receiver, events, pc) = receiver(vec![known]);
    let target = Target::Known(KnownPc { key: pc.public, address: Some(localhost(receiver.port())) });
    let sender = phone(&id, target);
    wait_event(&sender, connected);
    until("the PC sees the phone", || receiver.snapshot().phase == Phase::Connected);
    (receiver, events, pc, sender, id)
}

/// Forwards datagrams both ways with loss, jitter and reordering.
fn bad_network(target: SocketAddr, stop: Arc<AtomicBool>) -> SocketAddr {
    let near = UdpSocket::bind(localhost(0)).unwrap();
    let far = UdpSocket::bind(localhost(0)).unwrap();
    let address = near.local_addr().unwrap();
    near.set_nonblocking(true).unwrap();
    far.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let mut random = Random(99);
        let mut waiting: Vec<(Instant, bool, Vec<u8>)> = Vec::new();
        let mut phone = None;
        let mut buffer = [0; 2000];
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            for (socket, outward) in [(&near, true), (&far, false)] {
                while let Ok((len, from)) = socket.recv_from(&mut buffer) {
                    if outward {
                        phone = Some(from);
                    }
                    if random.next() < 0.01 {
                        continue;
                    }
                    let copies = if random.next() < 0.01 { 2 } else { 1 };
                    for _ in 0..copies {
                        let delay = Duration::from_secs_f64(0.001 + random.next().powi(3) * 0.02);
                        waiting.push((now + delay, outward, buffer[..len].to_vec()));
                    }
                }
            }
            waiting.retain(|(at, outward, packet)| {
                if *at > now {
                    return true;
                }
                let _ = match (outward, phone) {
                    (true, _) => far.send_to(packet, target),
                    (false, Some(phone)) => near.send_to(packet, phone),
                    _ => Ok(0),
                };
                false
            });
            thread::sleep(Duration::from_millis(1));
        }
    });
    address
}

/// Runs something every 10 ms without accumulating error.
fn every_frame(speed: f64, count: u32, mut run: impl FnMut(u32)) {
    let start = Instant::now();
    for i in 0..count {
        let due = start + Duration::from_secs_f64(f64::from(i + 1) * 0.01 / speed);
        thread::sleep(due.saturating_duration_since(Instant::now()));
        run(i);
    }
}

#[test]
fn pairs_and_streams_through_a_bad_network() {
    let (receiver, events, _) = receiver(vec![]);
    let stop = Arc::new(AtomicBool::new(false));
    let proxy = bad_network(localhost(receiver.port()), stop.clone());
    let mut code = local_code(&receiver);
    code.port = proxy.port();
    let sender = phone(&Identity::generate().unwrap(), Target::Pair(code));
    wait_event(&sender, connected);
    until("paired", || {
        events.lock().unwrap().iter().any(|e| matches!(e, Event::Paired(p) if p.name == "Test phone"))
    });

    let mut feed = receiver.open_output(48_000);
    let device = thread::spawn(move || {
        let mut audio = Vec::new();
        let mut block = [0.0; FRAME];
        every_frame(1.0, 1300, |_| {
            feed.fill(&mut block);
            audio.extend_from_slice(&block);
        });
        audio
    });
    // The phone's clock runs 200 ppm fast.
    every_frame(1.0002, 1250, |i| {
        let samples = std::array::from_fn(|k| {
            let t = (i as usize * FRAME + k) as f64 / 48_000.0;
            (16_000.0 * (std::f64::consts::TAU * 440.0 * t).sin()) as i16
        });
        sender.push_frame(&samples);
    });
    let (snapshot, underruns) = (receiver.snapshot(), receiver.underruns());
    let audio = device.join().unwrap();
    stop.store(true, Ordering::Relaxed);

    let settled = &audio[4 * 48_000..12 * 48_000];
    let snrs = window_snrs(settled, 440.0);
    let (p10, median) = (snrs[snrs.len() / 10], snrs[snrs.len() / 2]);
    println!(
        "median {median:.1} dB, p10 {p10:.1} dB, step {:.4}, underruns {}, {:.0} ms, {:?}",
        largest_step(settled),
        underruns,
        snapshot.latency_ms,
        snapshot.stats
    );
    if largest_step(settled) >= 0.15 {
        // Shows what the click looks like.
        let at = (1..settled.len()).find(|i| (settled[*i] - settled[i - 1]).abs() >= 0.15).unwrap();
        println!("click at {at}: {:?}", &settled[at.saturating_sub(12)..(at + 12).min(settled.len())]);
    }
    let stats = snapshot.stats.unwrap();
    // Generous, since a busy build machine adds its own hiccups.
    // Opus leaves this tone at 36 dB.
    assert!(median > 33.0);
    assert!(stats.loss_pct < 1.0, "every frame travels four times");
    assert!(snapshot.latency_ms > 20.0 && snapshot.latency_ms < 180.0);
    assert!((snapshot.levels.peak_db + 6.2).abs() < 1.5);
    assert!(sender.rtt_ms().is_some());
    // The tone moves 0.028 per sample; a click would be far above this.
    assert!(largest_step(settled) < 0.15);
}

#[test]
fn pairing_codes_work_once_and_only_while_open() {
    let (receiver, _, _) = receiver(vec![]);
    let code = local_code(&receiver);
    let first = phone(&Identity::generate().unwrap(), Target::Pair(code.clone()));
    wait_event(&first, connected);
    until("paired", || receiver.phones().len() == 1);

    let ended = |code: PairingUri| {
        let sender = phone(&Identity::generate().unwrap(), Target::Pair(code));
        wait_event(&sender, |e| matches!(e, SenderEvent::Ended(_)))
    };
    let expired = SenderEvent::Ended(End::PairingExpired);
    assert_eq!(ended(code.clone()), expired, "used code");
    let open = local_code(&receiver);
    assert_eq!(ended(code), expired, "old code while a new one is open");
    receiver.cancel_pairing();
    assert_eq!(ended(open.clone()), expired, "cancelled");
    let mut nobody = open;
    nobody.key = Identity::generate().unwrap().public;
    assert_eq!(ended(nobody), SenderEvent::Ended(End::PairingFailed), "other PC");
    assert_eq!(receiver.phones().len(), 1);
    assert_eq!(receiver.snapshot().phase, Phase::Connected, "the first phone is untouched");
}

#[test]
fn reconnects_when_the_pc_restarts() {
    let (receiver, _, pc, sender, id) = connected_pair();
    let port = receiver.port();
    assert_eq!(receiver.phones()[0].name, "Test phone", "the name is refreshed");
    drop(receiver);
    wait_event(&sender, |e| *e == SenderEvent::Reconnecting);
    let known = PairedPhone { key: id.public, name: "x".into(), last_seen: 0 };
    let (receiver, _) = receiver_at(&pc, vec![known], port).unwrap();
    wait_event(&sender, connected);
    until("connected", || receiver.snapshot().phase == Phase::Connected);
    assert!(matches!(receiver_at(&pc, vec![], port), Err(StartError::PortInUse)));
}

#[test]
fn mute_travels_both_ways() {
    let (receiver, _, _, sender, _) = connected_pair();
    receiver.set_muted(true);
    wait_event(&sender, |e| *e == SenderEvent::Muted(true));
    assert_eq!(sender.push_frame(&[9000; FRAME]), -100.0);
    sender.set_muted(false);
    until("unmuted from the phone", || !receiver.snapshot().muted);
    sender.set_muted(true);
    until("muted from the phone", || receiver.snapshot().muted);
    sender.set_battery(Some(55));
    until("battery", || receiver.snapshot().phone.is_some_and(|p| p.battery == Some(55)));
}

#[test]
fn disconnecting_and_forgetting_are_final() {
    let (receiver, _, _, sender, _) = connected_pair();
    receiver.disconnect();
    assert_eq!(wait_event(&sender, |e| matches!(e, SenderEvent::Ended(_))), SenderEvent::Ended(End::ByPc));

    let (receiver, events, pc, sender, id) = connected_pair();
    assert!(!receiver.forget("nobody"));
    let phone_id = receiver.phones()[0].id();
    assert!(receiver.forget(&phone_id));
    wait_event(&sender, |e| *e == SenderEvent::Ended(End::Forgotten));
    assert!(events.lock().unwrap().contains(&Event::PhonesChanged(vec![])));
    let target = Target::Known(KnownPc { key: pc.public, address: Some(localhost(receiver.port())) });
    let sender = phone(&id, target);
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(sender.next_event(Duration::ZERO), Some(SenderEvent::Connecting));
    assert_eq!(sender.next_event(Duration::ZERO), None, "a stranger gets no answer");
}

#[test]
fn replayed_handshakes_do_not_cut_the_session() {
    let id = Identity::generate().unwrap();
    let known = PairedPhone { key: id.public, name: "x".into(), last_seen: 0 };
    let (receiver, _, pc) = receiver(vec![known]);
    let to = localhost(receiver.port());
    let socket = UdpSocket::bind(localhost(0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut buffer = [0; 2000];

    // A connection by hand, keeping the raw first message.
    let mut init = Initiator::new(&id, &pc.public, None, "x").unwrap();
    let recorded = handshake_packet(PacketType::HelloInit, &init.message);
    socket.send_to(&recorded, to).unwrap();
    let len = socket.recv(&mut buffer).unwrap();
    let Some(Packet::Handshake(_, answer)) = Packet::parse(&buffer[..len]) else { panic!() };
    let hello = init.read(answer).unwrap();
    let mut session = init.finish(hello.session).unwrap();
    assert_ne!(receiver.snapshot().phase, Phase::Connected, "an answer alone proves nothing");
    let ping = Message::Ping(Ping { t: 1, muted: false, battery: Some(10), rtt: None, signal: None });
    let mut packet = [0; MAX_PACKET];
    let len = session.seal_message(&ping, &mut packet).unwrap();
    let recorded_data = packet[..len].to_vec();
    socket.send_to(&recorded_data, to).unwrap();
    until("connected", || receiver.snapshot().phase == Phase::Connected);

    // An attacker repeats both packets from somewhere else, and adds garbage.
    let attacker = UdpSocket::bind(localhost(0)).unwrap();
    for i in 0..60_u8 {
        attacker.send_to(&recorded, to).unwrap();
        attacker.send_to(&recorded_data, to).unwrap();
        attacker.send_to(&vec![i; usize::from(i) * 9], to).unwrap();
    }
    let len = session.seal_message(&ping, &mut packet).unwrap();
    socket.send_to(&packet[..len], to).unwrap();
    thread::sleep(Duration::from_millis(200));
    let snapshot = receiver.snapshot();
    assert_eq!(snapshot.phase, Phase::Connected);
    assert_eq!(snapshot.phone.unwrap().battery, Some(10));
    // Pongs keep going to the real phone.
    let mut pongs = 0;
    socket.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    while let Ok(len) = socket.recv(&mut buffer) {
        pongs += usize::from(matches!(Packet::parse(&buffer[..len]), Some(Packet::Data { .. })));
    }
    assert_eq!(pongs, 2);
}

#[test]
fn a_phone_from_before_opus_still_works() {
    let id = Identity::generate().unwrap();
    let known = PairedPhone { key: id.public, name: "x".into(), last_seen: 0 };
    let (receiver, _, pc) = receiver(vec![known]);
    let to = localhost(receiver.port());
    let socket = UdpSocket::bind(localhost(0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut buffer = [0; 2000];
    let mut init = Initiator::new(&id, &pc.public, None, "x").unwrap();
    socket.send_to(&handshake_packet(PacketType::HelloInit, &init.message), to).unwrap();
    let len = socket.recv(&mut buffer).unwrap();
    let Some(Packet::Handshake(_, answer)) = Packet::parse(&buffer[..len]) else { panic!() };
    let hello = init.read(answer).unwrap();
    let mut session = init.finish(hello.session).unwrap();

    // What version 0.3 sends, byte for byte.
    let mut packet = [0; MAX_PACKET];
    let ping = b"\x02{\"t\":1,\"muted\":false,\"battery\":50,\"rtt\":4}";
    let len = session.seal(ping, &mut packet).unwrap();
    socket.send_to(&packet[..len], to).unwrap();
    every_frame(1.0, 50, |seq| {
        let mut body = [0; AUDIO_BODY];
        encode_audio(&mut body, seq, false, &[16_384; FRAME]);
        let len = session.seal(&body, &mut packet).unwrap();
        socket.send_to(&packet[..len], to).unwrap();
    });
    let snapshot = receiver.snapshot();
    assert_eq!(snapshot.phone.unwrap().battery, Some(50));
    assert!((snapshot.levels.peak_db + 6.0).abs() < 1.0, "{:?}", snapshot.levels);
    assert!(!snapshot.weak_signal);
}

#[test]
fn handshakes_are_rate_limited() {
    let (receiver, _, pc) = receiver(vec![]);
    receiver.begin_pairing();
    let socket = UdpSocket::bind(localhost(0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let id = Identity::generate().unwrap();
    for _ in 0..100 {
        let init = Initiator::new(&id, &pc.public, Some(&[0; 32]), "x").unwrap();
        assert!(Responder::read(&pc, true, &init.message).is_some());
        socket
            .send_to(&handshake_packet(PacketType::PairInit, &init.message), localhost(receiver.port()))
            .unwrap();
    }
    let mut buffer = [0; 2000];
    let mut answers = 0;
    while socket.recv(&mut buffer).is_ok() {
        answers += 1;
    }
    assert!((10..45).contains(&answers), "{answers}");
}

#[test]
fn records_without_a_sound_device() {
    let (receiver, _, _, sender, _) = connected_pair();
    let path = std::env::temp_dir().join(format!("frequency-loopback-{}.wav", std::process::id()));
    assert!(receiver.stop_recording().is_none());
    receiver.start_recording(&path).unwrap();
    every_frame(1.0, 100, |_| {
        sender.push_frame(&std::array::from_fn(|i| if i % 48 < 24 { 8000 } else { -8000 }));
    });
    assert_eq!(receiver.stop_recording().unwrap().unwrap(), path);
    let mut wav = hound::WavReader::open(&path).unwrap();
    let samples: Vec<i32> = wav.samples().map(Result::unwrap).collect();
    std::fs::remove_file(&path).unwrap();
    assert!(samples.len().abs_diff(48_000) < 10_000, "{}", samples.len());
    assert!(samples.iter().any(|s| *s > 1_900_000));
}
