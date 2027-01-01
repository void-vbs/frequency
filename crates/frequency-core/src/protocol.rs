//! Packet encoding and decoding. Every parser takes untrusted bytes and
//! returns `None` instead of panicking.

use crate::FRAME;
use crate::codec::{OPUS_BYTES, OpusFrame};
use serde::{Deserialize, Serialize};

pub const VERSION: u8 = 1;
/// Largest datagram either side sends or accepts.
pub const MAX_PACKET: usize = 1400;
/// type, version, session, nonce.
pub const DATA_HEADER: usize = 2 + 4 + 8;
pub const AEAD_TAG: usize = 16;
/// kind, seq, flags, samples.
pub const AUDIO_BODY: usize = 1 + 4 + 1 + FRAME * 2;
/// Opus frames that fit in one datagram.
pub const MAX_BUNDLE: usize = 8;
/// Age and flag, then the frame.
const OPUS_ENTRY: usize = 1 + OPUS_BYTES;
const MUTED: u8 = 0x80;
const MAX_NAME_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketType {
    PairInit = 0x01,
    PairResp = 0x02,
    HelloInit = 0x03,
    HelloResp = 0x04,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Packet<'a> {
    Handshake(PacketType, &'a [u8]),
    Data { session: u32, nonce: u64, ciphertext: &'a [u8] },
}

impl<'a> Packet<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() > MAX_PACKET {
            return None;
        }
        let (&[kind, version], rest) = bytes.split_first_chunk::<2>()?;
        if version != VERSION {
            return None;
        }
        let kind = match kind {
            0x01 => PacketType::PairInit,
            0x02 => PacketType::PairResp,
            0x03 => PacketType::HelloInit,
            0x04 => PacketType::HelloResp,
            0x10 => {
                let (session, rest) = rest.split_first_chunk::<4>()?;
                let (nonce, ciphertext) = rest.split_first_chunk::<8>()?;
                if ciphertext.len() < AEAD_TAG + 1 {
                    return None;
                }
                return Some(Packet::Data {
                    session: u32::from_le_bytes(*session),
                    nonce: u64::from_le_bytes(*nonce),
                    ciphertext,
                });
            }
            _ => return None,
        };
        (!rest.is_empty()).then_some(Packet::Handshake(kind, rest))
    }
}

pub fn handshake_packet(kind: PacketType, message: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(2 + message.len());
    packet.extend([kind as u8, VERSION]);
    packet.extend_from_slice(message);
    packet
}

pub fn write_data_header(out: &mut [u8; DATA_HEADER], session: u32, nonce: u64) {
    out[0] = 0x10;
    out[1] = VERSION;
    out[2..6].copy_from_slice(&session.to_le_bytes());
    out[6..14].copy_from_slice(&nonce.to_le_bytes());
}

/// Payload of both handshake messages.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hello {
    pub name: String,
    pub session: u32,
    /// This side can receive `OPUS` messages. Missing before 0.5.
    #[serde(default)]
    pub opus: bool,
}

impl Hello {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut hello: Hello = serde_json::from_slice(bytes).ok()?;
        hello.name = clean_name(&hello.name);
        Some(hello)
    }
}

/// Names come from the other device and end up on screen: no control or
/// direction-changing characters, and a bounded length.
pub fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim();
    if name.is_empty() { "?".into() } else { name.into() }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ping {
    /// The phone's clock, echoed back in the pong.
    pub t: u64,
    pub muted: bool,
    #[serde(default)]
    pub battery: Option<u8>,
    /// Last round trip the phone measured, so the PC can estimate latency.
    #[serde(default)]
    pub rtt: Option<u32>,
    /// Strength of the phone's Wi-Fi, in dBm.
    #[serde(default)]
    pub signal: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pong {
    pub t: u64,
    /// Set while the PC wants a mute state the phone has not confirmed yet.
    #[serde(default)]
    pub mute_request: Option<bool>,
    #[serde(default)]
    pub level_db: f32,
    /// Percentage of the last seconds that the PC had to make up.
    #[serde(default)]
    pub loss: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Control {
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ByeReason {
    /// The person ended it: do not reconnect.
    User = 0,
    /// The program is closing: keep trying.
    Shutdown = 1,
    /// Another phone took over: do not reconnect.
    Replaced = 2,
    /// The pairing was deleted.
    Forgotten = 3,
}

impl ByeReason {
    fn parse(body: &[u8]) -> Self {
        match body.first() {
            Some(1) => Self::Shutdown,
            Some(2) => Self::Replaced,
            Some(3) => Self::Forgotten,
            _ => Self::User,
        }
    }
}

/// Frames of an `OPUS` message, oldest first: how many frames before `seq`,
/// whether the phone was muted, and the contents.
#[derive(Debug, Clone, PartialEq)]
pub struct OpusFrames<'a>(&'a [[u8; OPUS_ENTRY]]);

impl<'a> Iterator for OpusFrames<'a> {
    type Item = (u8, bool, &'a OpusFrame);

    fn next(&mut self) -> Option<Self::Item> {
        let (entry, rest) = self.0.split_first()?;
        self.0 = rest;
        let (head, frame) = entry.split_first()?;
        Some((head & !MUTED, head & MUTED != 0, frame.try_into().ok()?))
    }
}

/// Decrypted content of a DATA packet.
#[derive(Debug, PartialEq)]
pub enum Message<'a> {
    Audio {
        seq: u32,
        muted: bool,
        /// `FRAME` little endian i16 samples.
        pcm: &'a [u8],
    },
    Opus {
        seq: u32,
        frames: OpusFrames<'a>,
    },
    Ping(Ping),
    Pong(Pong),
    Control(Control),
    Bye(ByeReason),
}

impl<'a> Message<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (&kind, body) = bytes.split_first()?;
        match kind {
            0x01 => {
                if bytes.len() != AUDIO_BODY {
                    return None;
                }
                let (seq, rest) = body.split_first_chunk::<4>()?;
                let (&flags, pcm) = rest.split_first()?;
                Some(Message::Audio { seq: u32::from_le_bytes(*seq), muted: flags & 1 != 0, pcm })
            }
            0x02 => serde_json::from_slice(body).ok().map(Message::Ping),
            0x03 => serde_json::from_slice(body).ok().map(Message::Pong),
            0x04 => serde_json::from_slice(body).ok().map(Message::Control),
            0x05 => Some(Message::Bye(ByeReason::parse(body))),
            0x06 => {
                let (seq, rest) = body.split_first_chunk::<4>()?;
                let (entries, extra) = rest.as_chunks::<OPUS_ENTRY>();
                if !extra.is_empty() || !(1..=MAX_BUNDLE).contains(&entries.len()) {
                    return None;
                }
                Some(Message::Opus { seq: u32::from_le_bytes(*seq), frames: OpusFrames(entries) })
            }
            _ => None,
        }
    }

    /// Encodes everything except audio, which has its own allocation-free path.
    pub fn encode(&self) -> Vec<u8> {
        fn json(kind: u8, value: &impl Serialize) -> Vec<u8> {
            let mut out = vec![kind];
            serde_json::to_writer(&mut out, value).expect("plain structs always serialize");
            out
        }
        match self {
            Message::Audio { seq, muted, pcm } => {
                let mut out = vec![0x01];
                out.extend(seq.to_le_bytes());
                out.push(u8::from(*muted));
                out.extend_from_slice(pcm);
                out
            }
            Message::Opus { seq, frames } => {
                let mut out = Vec::new();
                encode_opus(&mut out, *seq, frames.clone());
                out
            }
            Message::Ping(v) => json(0x02, v),
            Message::Pong(v) => json(0x03, v),
            Message::Control(v) => json(0x04, v),
            Message::Bye(reason) => vec![0x05, *reason as u8],
        }
    }
}

pub fn encode_audio(out: &mut [u8; AUDIO_BODY], seq: u32, muted: bool, samples: &[i16; FRAME]) {
    out[0] = 0x01;
    out[1..5].copy_from_slice(&seq.to_le_bytes());
    out[5] = u8::from(muted);
    for (chunk, sample) in out[6..].as_chunks_mut::<2>().0.iter_mut().zip(samples) {
        *chunk = sample.to_le_bytes();
    }
}

/// Fills `out`, which must be empty. Without frames it stays so.
pub fn encode_opus<'a>(out: &mut Vec<u8>, seq: u32, frames: impl Iterator<Item = (u8, bool, &'a OpusFrame)>) {
    for (age, muted, frame) in frames.take(MAX_BUNDLE) {
        if out.is_empty() {
            out.push(0x06);
            out.extend(seq.to_le_bytes());
        }
        out.push(age | if muted { MUTED } else { 0 });
        out.extend_from_slice(frame);
    }
}

/// `pcm` must hold `FRAME` samples; anything missing is left as silence.
pub fn decode_pcm(pcm: &[u8]) -> [f32; FRAME] {
    let mut out = [0.0; FRAME];
    for (sample, chunk) in out.iter_mut().zip(pcm.as_chunks::<2>().0) {
        *sample = f32::from(i16::from_le_bytes(*chunk)) / 32768.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_packets() {
        assert_eq!(Packet::parse(&[]), None);
        assert_eq!(Packet::parse(&[0x10]), None);
        assert_eq!(Packet::parse(&[0x01, 1]), None, "empty handshake");
        assert_eq!(Packet::parse(&[0x01, 2, 0]), None, "other version");
        assert_eq!(Packet::parse(&[0x77, 1, 0]), None, "unknown type");
        assert_eq!(Packet::parse(&[0x01; MAX_PACKET + 1]), None, "too long");
        let mut data = vec![0x10, 1];
        data.resize(DATA_HEADER + AEAD_TAG, 0);
        assert_eq!(Packet::parse(&data), None, "no room for a message");
        data.push(0);
        assert!(Packet::parse(&data).is_some());
        for len in 0..data.len() {
            let _ = Packet::parse(&data[..len]);
        }
    }

    #[test]
    fn data_header_round_trip() {
        let mut header = [0; DATA_HEADER];
        write_data_header(&mut header, 0xdead_beef, 0x0102_0304_0506_0708);
        let mut packet = header.to_vec();
        packet.extend([9; 20]);
        assert_eq!(
            Packet::parse(&packet),
            Some(Packet::Data { session: 0xdead_beef, nonce: 0x0102_0304_0506_0708, ciphertext: &[9; 20] })
        );
    }

    #[test]
    fn rejects_malformed_messages() {
        assert_eq!(Message::parse(&[]), None);
        assert_eq!(Message::parse(&[0x99]), None);
        assert_eq!(Message::parse(&[0x01; AUDIO_BODY - 1]), None);
        assert_eq!(Message::parse(&[0x01; AUDIO_BODY + 1]), None);
        for kind in 2..=4 {
            assert_eq!(Message::parse(&[kind]), None);
            assert_eq!(Message::parse(&[kind, b'{', b'"', 0xff]), None);
            assert_eq!(Message::parse(&[&[kind][..], b"[1,2]"].concat()), None);
        }
        assert_eq!(Message::parse(b"\x02{\"t\":-1,\"muted\":true}"), None);
        assert_eq!(Message::parse(b"\x02{\"t\":1,\"muted\":true,\"battery\":300}"), None);
        // Pseudo-random bytes must never panic.
        let mut x = 0x1234_5678_u32;
        for len in 0..2000 {
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (x >> 24) as u8
                })
                .collect();
            let _ = (Packet::parse(&bytes), Message::parse(&bytes), Hello::parse(&bytes));
        }
    }

    #[test]
    fn message_round_trip() {
        for message in [
            Message::Ping(Ping { t: 7, muted: true, battery: Some(80), rtt: Some(4), signal: Some(-60) }),
            Message::Pong(Pong { t: 7, mute_request: Some(false), level_db: -12.5, loss: Some(0.5) }),
            Message::Control(Control { muted: true }),
            Message::Bye(ByeReason::Replaced),
        ] {
            assert_eq!(Message::parse(&message.encode()), Some(message));
        }
        // Before 0.5 these messages had fewer fields.
        let old = Ping { t: 1, muted: false, battery: None, rtt: None, signal: None };
        assert_eq!(Message::parse(b"\x02{\"t\":1,\"muted\":false}"), Some(Message::Ping(old)));
        assert!(!Hello::parse(b"{\"name\":\"a\",\"session\":1}").unwrap().opus);
        assert_eq!(Message::parse(&[0x05]), Some(Message::Bye(ByeReason::User)));

        let samples: [i16; FRAME] = std::array::from_fn(|i| (i as i16) * 68 - 16000);
        let mut body = [0; AUDIO_BODY];
        encode_audio(&mut body, 42, true, &samples);
        let Some(Message::Audio { seq: 42, muted: true, pcm }) = Message::parse(&body) else {
            panic!("audio did not survive");
        };
        for (a, b) in decode_pcm(pcm).iter().zip(samples) {
            assert_eq!(*a * 32768.0, f32::from(b));
        }
    }

    #[test]
    fn opus_round_trip() {
        let frames: Vec<OpusFrame> = (0..MAX_BUNDLE as u8).map(|i| [i; OPUS_BYTES]).collect();
        let sent: Vec<_> = frames.iter().rev().map(|f| (f[0], f[0] == 2, f)).collect();
        let mut body = Vec::new();
        encode_opus(&mut body, 42, sent.iter().copied());
        assert!(DATA_HEADER + body.len() + AEAD_TAG <= MAX_PACKET);
        let Some(Message::Opus { seq: 42, frames }) = Message::parse(&body) else { panic!() };
        assert_eq!(frames.clone().collect::<Vec<_>>(), sent);
        assert_eq!(Message::Opus { seq: 42, frames }.encode(), body);
        for len in 0..body.len() {
            let whole = len > 5 && (len - 5) % OPUS_ENTRY == 0;
            assert_eq!(Message::parse(&body[..len]).is_some(), whole, "{len}");
        }
        body.extend([0; OPUS_ENTRY]);
        assert_eq!(Message::parse(&body), None, "too many");
        body.clear();
        encode_opus(&mut body, 42, std::iter::empty());
        assert!(body.is_empty());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Pixel\n\u{202e}9 "), "Pixel9");
        assert_eq!(clean_name("\u{0}"), "?");
        assert_eq!(clean_name(&"x".repeat(500)).len(), 64);
        assert!(Hello::parse(b"{\"name\":\"a\"}").is_none());
    }
}
