//! Everything that happens to the sound between the network and the device.

pub mod chain;
pub mod conceal;
#[cfg(feature = "deep")]
pub mod deep;
pub mod jitter;
pub mod output;
pub mod polish;
pub mod recorder;
pub mod resample;
pub mod voice;

pub fn to_db(amplitude: f32) -> f32 {
    (20.0 * amplitude.max(1e-5).log10()).max(-100.0)
}

pub fn from_db(db: f32) -> f32 {
    10_f32.powf(db / 20.0)
}
