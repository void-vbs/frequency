//! Pairing codes: the `frequency://` address and the one-use token in it.

use crate::crypto::{PublicKey, random};
use crate::protocol::clean_name;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

pub const TOKEN_LIFETIME: Duration = Duration::from_secs(120);
const MAX_URI: usize = 1024;
const MAX_HOSTS: usize = 8;

pub fn encode_key(key: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(key)
}

pub fn decode_key(text: &str) -> Option<[u8; 32]> {
    URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()
}

/// Short stable name for a device, derived from its public key.
pub fn device_id(key: &PublicKey) -> String {
    encode_key(&key[..12])
}

/// What the QR code says.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingUri {
    pub key: PublicKey,
    pub token: [u8; 32],
    pub hosts: Vec<Ipv4Addr>,
    pub port: u16,
    pub name: String,
}

impl std::fmt::Debug for PairingUri {
    // By hand so that the token never reaches a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PairingUri({}, {:?}:{})", self.name, self.hosts, self.port)
    }
}

impl std::fmt::Display for PairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hosts: Vec<_> = self.hosts.iter().map(Ipv4Addr::to_string).collect();
        write!(
            f,
            "frequency://pair?v=1&k={}&t={}&h={}&p={}&n={}",
            encode_key(&self.key),
            encode_key(&self.token),
            hosts.join(","),
            self.port,
            utf8_percent_encode(&self.name, NON_ALPHANUMERIC)
        )
    }
}

impl PairingUri {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() > MAX_URI {
            return None;
        }
        let query = text.strip_prefix("frequency://pair")?;
        let query = query.strip_prefix('/').unwrap_or(query).strip_prefix('?')?;
        let field = |name: &str| {
            let mut values = query.split('&').filter_map(|pair| pair.split_once('='));
            let value = values.find(|(key, _)| *key == name)?.1;
            Some(value)
        };
        if field("v")? != "1" {
            return None;
        }
        let hosts: Vec<Ipv4Addr> =
            field("h")?.split(',').take(MAX_HOSTS).map(|h| h.parse().ok()).collect::<Option<_>>()?;
        // A code must not be able to point the phone at the whole internet.
        if !hosts.iter().all(|h| crate::net::is_lan(*h)) {
            return None;
        }
        Some(Self {
            key: decode_key(field("k")?)?,
            token: decode_key(field("t")?)?,
            hosts,
            port: field("p")?.parse().ok().filter(|p| *p != 0)?,
            name: clean_name(&percent_decode_str(field("n")?).decode_utf8().ok()?),
        })
    }
}

/// Life of the current token: it ends when used, cancelled, replaced or old.
#[derive(Default)]
pub struct TokenStore(Option<([u8; 32], Instant)>);

impl TokenStore {
    /// Creates a token, which cancels the previous one.
    pub fn issue(&mut self, now: Instant) -> [u8; 32] {
        let token = random();
        self.0 = Some((token, now + TOKEN_LIFETIME));
        token
    }

    pub fn current(&self, now: Instant) -> Option<&[u8; 32]> {
        self.0.as_ref().filter(|(_, end)| now < *end).map(|(token, _)| token)
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// True once: only when `token` is the current one and still valid.
    pub fn consume(&mut self, token: &[u8; 32], now: Instant) -> bool {
        let valid = self.current(now) == Some(token);
        if valid {
            self.clear();
        }
        valid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PairingUri {
        PairingUri {
            key: [0xfb; 32],
            token: [0x7f; 32],
            hosts: vec![Ipv4Addr::new(192, 168, 1, 20), Ipv4Addr::new(10, 0, 0, 2)],
            port: 47800,
            name: "PC de Ñoño & co=1".into(),
        }
    }

    #[test]
    fn uri_round_trip() {
        let text = sample().to_string();
        assert!(text.starts_with("frequency://pair?v=1&k="));
        assert_eq!(PairingUri::parse(&text), Some(sample()));
        assert!(!format!("{:?}", sample()).contains("f39"), "debug output hides the token");
    }

    #[test]
    fn malformed_uris_are_rejected() {
        let good = sample().to_string();
        for (from, to) in [
            ("frequency:", "http:"),
            ("v=1", "v=2"),
            ("&t=", "&x="),
            ("&k=", "&k=!"),
            ("p=47800", "p=0"),
            ("p=47800", "p=70000"),
            ("192.168.1.20", "8.8.8.8"),
            ("192.168.1.20", "example.com"),
            ("n=PC", "n=%ff"),
        ] {
            assert_eq!(PairingUri::parse(&good.replacen(from, to, 1)), None, "{to}");
        }
        for end in 0..good.len() - 40 {
            assert_eq!(PairingUri::parse(&good[..end]), None);
        }
        assert_eq!(PairingUri::parse(&"x".repeat(5000)), None);
        assert_eq!(PairingUri::parse(""), None);
        assert_eq!(PairingUri::parse("frequency://pair"), None);
    }

    #[test]
    fn token_expires_and_works_once() {
        let mut store = TokenStore::default();
        let start = Instant::now();
        let token = store.issue(start);
        assert!(!store.consume(&[0; 32], start));
        assert!(store.consume(&token, start));
        assert!(!store.consume(&token, start), "reused");

        let token = store.issue(start);
        assert!(!store.consume(&token, start + TOKEN_LIFETIME), "expired");

        let old = store.issue(start);
        let new = store.issue(start);
        assert!(!store.consume(&old, start), "replaced");
        assert!(store.consume(&new, start));

        let cancelled = store.issue(start);
        store.clear();
        assert!(!store.consume(&cancelled, start));
    }
}
