//! Noise handshakes and the encrypted session, all on top of `snow`.

use crate::protocol::{self, AEAD_TAG, DATA_HEADER, Hello, MAX_PACKET, Message};
use crate::{FRAME, protocol::AUDIO_BODY};
use snow::{Builder, HandshakeState, StatelessTransportState};
use zeroize::Zeroizing;

const PAIR_PATTERN: &str = "Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s";
const HELLO_PATTERN: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"frequency/1";
const REPLAY_WINDOW: u64 = 1024;

pub type PublicKey = [u8; 32];

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("noise: {0}")]
    Noise(#[from] snow::Error),
    #[error("malformed handshake")]
    Malformed,
}

/// Long-term identity of a device.
#[derive(Clone)]
pub struct Identity {
    private: Zeroizing<[u8; 32]>,
    pub public: PublicKey,
}

impl Identity {
    pub fn generate() -> Result<Self, CryptoError> {
        let pair = Builder::new(HELLO_PATTERN.parse()?).generate_keypair()?;
        let private = Zeroizing::new(pair.private);
        Ok(Self {
            private: Zeroizing::new(private[..].try_into().map_err(|_| CryptoError::Malformed)?),
            public: pair.public[..].try_into().map_err(|_| CryptoError::Malformed)?,
        })
    }

    /// Private key followed by public key, for encrypted storage.
    pub fn to_bytes(&self) -> Zeroizing<[u8; 64]> {
        let mut out = Zeroizing::new([0; 64]);
        out[..32].copy_from_slice(&self.private[..]);
        out[32..].copy_from_slice(&self.public);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; 64] = bytes.try_into().ok()?;
        let mut private = Zeroizing::new([0; 32]);
        private.copy_from_slice(&bytes[..32]);
        Some(Self { private, public: bytes[32..].try_into().ok()? })
    }
}

fn builder<'a>(identity: &'a Identity, pattern: &str) -> Result<Builder<'a>, CryptoError> {
    Ok(Builder::new(pattern.parse()?).prologue(PROLOGUE)?.local_private_key(&identity.private[..])?)
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    getrandom::fill(&mut out).expect("the system has no randomness");
    out
}

/// The phone's half of a handshake. The same first message can be sent several
/// times; the first valid answer wins.
pub struct Initiator {
    state: HandshakeState,
    pub message: Vec<u8>,
    session: u32,
}

impl Initiator {
    /// With a token this is a pairing, without one a reconnection.
    pub fn new(
        identity: &Identity,
        remote: &PublicKey,
        token: Option<&[u8; 32]>,
        name: &str,
    ) -> Result<Self, CryptoError> {
        let mut builder = builder(identity, if token.is_some() { PAIR_PATTERN } else { HELLO_PATTERN })?
            .remote_public_key(remote)?;
        if let Some(token) = token {
            builder = builder.psk(2, token)?;
        }
        let mut state = builder.build_initiator()?;
        let session = u32::from_le_bytes(random());
        let message = write_hello(&mut state, name, session)?;
        Ok(Self { state, message, session })
    }

    /// Reads the answer. A wrong one changes nothing, so waiting can go on.
    pub fn read(&mut self, response: &[u8]) -> Option<Hello> {
        let mut payload = [0; MAX_PACKET];
        let len = self.state.read_message(response, &mut payload).ok()?;
        // Past this point the state is spent, but only the real PC gets here.
        Hello::parse(&payload[..len])
    }

    pub fn finish(self, remote_session: u32) -> Result<Session, CryptoError> {
        Session::new(self.state, self.session, remote_session)
    }
}

/// The PC's half: the first message, read but not answered yet.
pub struct Responder {
    state: HandshakeState,
    pub remote: PublicKey,
    pub hello: Hello,
}

impl Responder {
    pub fn read(identity: &Identity, pairing: bool, message: &[u8]) -> Option<Self> {
        let mut state = builder(identity, if pairing { PAIR_PATTERN } else { HELLO_PATTERN })
            .ok()?
            .build_responder()
            .ok()?;
        let mut payload = [0; MAX_PACKET];
        let len = state.read_message(message, &mut payload).ok()?;
        let remote = state.get_remote_static()?.try_into().ok()?;
        Some(Self { remote, hello: Hello::parse(&payload[..len])?, state })
    }

    /// Returns the answer and the session. The session proves nothing about the
    /// phone until its first valid packet arrives.
    pub fn answer(
        mut self,
        token: Option<&[u8; 32]>,
        name: &str,
        session: u32,
    ) -> Result<(Vec<u8>, Session), CryptoError> {
        if let Some(token) = token {
            self.state.set_psk(2, token)?;
        }
        let message = write_hello(&mut self.state, name, session)?;
        Ok((message, Session::new(self.state, session, self.hello.session)?))
    }
}

fn write_hello(state: &mut HandshakeState, name: &str, session: u32) -> Result<Vec<u8>, CryptoError> {
    let hello = Hello { name: protocol::clean_name(name), session };
    let payload = serde_json::to_vec(&hello).map_err(|_| CryptoError::Malformed)?;
    let mut message = vec![0; MAX_PACKET];
    let len = state.write_message(&payload, &mut message)?;
    message.truncate(len);
    Ok(message)
}

/// An encrypted channel. Sending uses a counter as nonce; receiving accepts
/// each nonce once.
pub struct Session {
    transport: StatelessTransportState,
    pub local_id: u32,
    remote_id: u32,
    next_nonce: u64,
    replay: ReplayWindow,
}

impl Session {
    fn new(state: HandshakeState, local_id: u32, remote_id: u32) -> Result<Self, CryptoError> {
        Ok(Self {
            transport: state.into_stateless_transport_mode()?,
            local_id,
            remote_id,
            next_nonce: 0,
            replay: ReplayWindow::default(),
        })
    }

    /// Encrypts into `out` and returns the datagram's length.
    pub fn seal(&mut self, plaintext: &[u8], out: &mut [u8; MAX_PACKET]) -> Option<usize> {
        if plaintext.len() + DATA_HEADER + AEAD_TAG > MAX_PACKET {
            return None;
        }
        let nonce = self.next_nonce;
        let (header, body) = out.split_first_chunk_mut::<DATA_HEADER>()?;
        protocol::write_data_header(header, self.remote_id, nonce);
        let len = self.transport.write_message(nonce, plaintext, body).ok()?;
        self.next_nonce += 1;
        Some(DATA_HEADER + len)
    }

    pub fn seal_message(&mut self, message: &Message, out: &mut [u8; MAX_PACKET]) -> Option<usize> {
        self.seal(&message.encode(), out)
    }

    pub fn seal_audio(
        &mut self,
        seq: u32,
        muted: bool,
        samples: &[i16; FRAME],
        out: &mut [u8; MAX_PACKET],
    ) -> Option<usize> {
        let mut body = [0; AUDIO_BODY];
        protocol::encode_audio(&mut body, seq, muted, samples);
        self.seal(&body, out)
    }

    /// Decrypts into `out`. `None` for forged, damaged or repeated packets.
    pub fn open<'o>(
        &mut self,
        nonce: u64,
        ciphertext: &[u8],
        out: &'o mut [u8; MAX_PACKET],
    ) -> Option<&'o [u8]> {
        if !self.replay.is_new(nonce) {
            return None;
        }
        let len = self.transport.read_message(nonce, ciphertext, out).ok()?;
        self.replay.mark(nonce);
        Some(&out[..len])
    }
}

/// Remembers which of the last 1024 nonces have been seen.
#[derive(Default)]
struct ReplayWindow {
    /// One past the highest nonce seen.
    end: u64,
    seen: [u64; (REPLAY_WINDOW / 64) as usize],
}

impl ReplayWindow {
    fn is_new(&self, nonce: u64) -> bool {
        // The last value is reserved by Noise.
        if nonce == u64::MAX {
            return false;
        }
        if nonce >= self.end {
            return true;
        }
        self.end - nonce <= REPLAY_WINDOW && self.seen[word(nonce)] & bit(nonce) == 0
    }

    fn mark(&mut self, nonce: u64) {
        if nonce >= self.end {
            if nonce - self.end >= REPLAY_WINDOW {
                self.seen = Default::default();
            } else {
                for skipped in self.end..nonce {
                    self.seen[word(skipped)] &= !bit(skipped);
                }
            }
            self.end = nonce + 1;
        }
        self.seen[word(nonce)] |= bit(nonce);
    }
}

fn word(nonce: u64) -> usize {
    (nonce % REPLAY_WINDOW / 64) as usize
}

fn bit(nonce: u64) -> u64 {
    1 << (nonce % 64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Control, Packet};

    fn handshake(phone_token: Option<[u8; 32]>, pc_token: Option<[u8; 32]>) -> Option<(Session, Session)> {
        let (pc, phone) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let mut init = Initiator::new(&phone, &pc.public, phone_token.as_ref(), "Phone").unwrap();
        let responder = Responder::read(&pc, phone_token.is_some(), &init.message)?;
        assert_eq!(responder.remote, phone.public);
        assert_eq!(responder.hello.name, "Phone");
        let (answer, pc_session) = responder.answer(pc_token.as_ref(), "PC", 77).unwrap();
        assert!(init.read(&answer[..answer.len() - 1]).is_none());
        assert!(init.read(b"garbage").is_none());
        let hello = init.read(&answer)?;
        assert_eq!(hello, Hello { name: "PC".into(), session: 77 });
        Some((init.finish(hello.session).unwrap(), pc_session))
    }

    fn open(session: &mut Session, packet: &[u8]) -> Option<Vec<u8>> {
        let Some(Packet::Data { nonce, ciphertext, .. }) = Packet::parse(packet) else { panic!("not data") };
        session.open(nonce, ciphertext, &mut [0; MAX_PACKET]).map(<[u8]>::to_vec)
    }

    #[test]
    fn both_handshakes_carry_messages_both_ways() {
        for token in [None, Some([5; 32])] {
            let (mut phone, mut pc) = handshake(token, token).unwrap();
            let mut buf = [0; MAX_PACKET];
            let message = Message::Control(Control { muted: true });
            let len = phone.seal_message(&message, &mut buf).unwrap();
            assert_eq!(open(&mut pc, &buf[..len]).unwrap(), message.encode());
            let len = pc.seal_message(&message, &mut buf).unwrap();
            assert_eq!(open(&mut phone, &buf[..len]).unwrap(), message.encode());
        }
    }

    #[test]
    fn wrong_token_is_noticed_by_the_phone() {
        assert!(handshake(Some([1; 32]), Some([2; 32])).is_none());
    }

    #[test]
    fn wrong_pc_key_is_rejected() {
        let [pc, other, phone] = [(); 3].map(|()| Identity::generate().unwrap());
        let init = Initiator::new(&phone, &other.public, None, "x").unwrap();
        assert!(Responder::read(&pc, false, &init.message).is_none());
        let init = Initiator::new(&phone, &pc.public, None, "x").unwrap();
        assert!(Responder::read(&pc, true, &init.message).is_none(), "pattern mix-up");
        for len in 0..init.message.len() {
            assert!(Responder::read(&pc, false, &init.message[..len]).is_none());
        }
    }

    #[test]
    fn replayed_damaged_and_foreign_packets_are_rejected() {
        let (mut phone, mut pc) = handshake(None, None).unwrap();
        let mut buf = [0; MAX_PACKET];
        let len = phone.seal(b"\x05", &mut buf).unwrap();
        let mut damaged = buf[..len].to_vec();
        damaged[len - 1] ^= 1;
        assert!(open(&mut pc, &damaged).is_none());
        let mut moved = buf[..len].to_vec();
        moved[6] ^= 1;
        assert!(open(&mut pc, &moved).is_none(), "nonce is authenticated");
        assert!(open(&mut pc, &buf[..len]).is_some());
        assert!(open(&mut pc, &buf[..len]).is_none(), "replay");
        assert!(open(&mut phone, &buf[..len]).is_none(), "reflection");
        let (_, mut stranger) = handshake(None, None).unwrap();
        assert!(open(&mut stranger, &buf[..len]).is_none());
    }

    #[test]
    fn replay_window_edges() {
        let mut w = ReplayWindow::default();
        for n in [0, 5, 3, 1023] {
            assert!(w.is_new(n));
            w.mark(n);
            assert!(!w.is_new(n));
        }
        assert!(w.is_new(4));
        w.mark(1024);
        assert!(!w.is_new(0), "slid out");
        assert!(w.is_new(1));
        assert!(!w.is_new(5));
        w.mark(1_000_000);
        assert!(!w.is_new(1024));
        assert!(w.is_new(1_000_000 - 1023));
        assert!(!w.is_new(1_000_000 - 1024));
        assert!(!w.is_new(u64::MAX));
        w.mark(u64::MAX - 1);
        assert!(!w.is_new(u64::MAX - 1));
    }

    #[test]
    fn identity_survives_storage() {
        let id = Identity::generate().unwrap();
        let back = Identity::from_bytes(&id.to_bytes()[..]).unwrap();
        assert_eq!(back.public, id.public);
        assert!(Identity::from_bytes(&[0; 63]).is_none());
    }
}
