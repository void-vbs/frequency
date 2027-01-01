//! Sound devices: which ones exist and playing on the chosen one.

use serde::Serialize;

#[cfg_attr(windows, path = "sound/windows.rs")]
#[cfg_attr(target_os = "linux", path = "sound/linux.rs")]
mod platform;

pub use platform::{Playing, devices};
#[cfg(target_os = "linux")]
pub use platform::{create_microphone, microphone, remove_microphone};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    /// Other programs can record what is played here.
    pub is_cable: bool,
}

/// The device to play on. Never falls back to the speakers.
pub fn choose<'a>(devices: &'a [OutputDevice], wanted: Option<&str>) -> Option<&'a OutputDevice> {
    match wanted {
        Some(id) => devices.iter().find(|d| d.id == id),
        None => devices.iter().find(|d| d.is_cable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_picks_the_speakers_on_its_own() {
        let device = |id: &str, is_cable| OutputDevice { id: id.into(), name: id.into(), is_cable };
        let (speakers, cable) = (device("a", false), device("b", true));
        let without = [speakers.clone()];
        assert_eq!(choose(&without, None), None);
        assert_eq!(choose(&without, Some("gone")), None);
        assert_eq!(choose(&without, Some("a")), Some(&speakers));
        assert_eq!(choose(&[speakers, cable.clone()], None), Some(&cable));
    }

    #[test]
    fn listing_devices_does_not_fail() {
        for device in devices() {
            println!("{device:?}");
        }
    }
}
