//! Core of Frequency: the protocol, the encryption and the audio path.
//!
//! The wire format and the reasons behind it are in `docs/ARCHITECTURE.md`.

pub mod audio;
pub mod codec;
pub mod crypto;
pub mod net;
pub mod pairing;
pub mod protocol;
pub mod receiver;
pub mod sender;
pub mod stream;

/// Sample rate of the stream.
pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in one 10 ms frame, which is also one datagram.
pub const FRAME: usize = 480;
pub const DEFAULT_PORT: u16 = 47_800;

/// Wall clock in milliseconds since the Unix epoch.
pub fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
