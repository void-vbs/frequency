//! What is kept between runs, all of it in the user's app data folder.

use crate::system;
use frequency_core::audio::jitter::BufferMode;
use frequency_core::audio::voice::{Preset, VoiceSettings};
use frequency_core::crypto::Identity;
use frequency_core::pairing::{decode_key, encode_key};
use frequency_core::receiver::PairedPhone;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Buffer {
    Low,
    Balanced,
    Stable,
}

impl From<Buffer> for BufferMode {
    fn from(buffer: Buffer) -> Self {
        match buffer {
            Buffer::Low => Self::Low,
            Buffer::Balanced => Self::Balanced,
            Buffer::Stable => Self::Stable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Auto,
    Es,
    En,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub gain_db: f32,
    pub noise_suppression: bool,
    /// Evens the volume and gives the voice the sound of a studio.
    pub studio: bool,
    pub voice: Preset,
    /// Semitones on top of the voice's own.
    pub voice_pitch: f32,
    pub voice_formant: f32,
    /// Percent.
    pub voice_intensity: f32,
    pub buffer: Buffer,
    pub output_device: Option<String>,
    pub autostart: bool,
    pub close_to_tray: bool,
    /// Only matters on desktops that place windows side by side.
    pub floating_window: bool,
    pub theme: Theme,
    pub lang: Lang,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            noise_suppression: true,
            studio: true,
            voice: Preset::Natural,
            voice_pitch: 0.0,
            voice_formant: 0.0,
            voice_intensity: 100.0,
            buffer: Buffer::Balanced,
            output_device: None,
            autostart: false,
            close_to_tray: true,
            floating_window: true,
            theme: Theme::System,
            lang: Lang::Auto,
        }
    }
}

impl Settings {
    /// Applies a partial change from the interface. `None` when any part of it
    /// is not valid, in which case nothing changes.
    pub fn patched(&self, patch: &Value) -> Option<Self> {
        let mut all = serde_json::to_value(self).ok()?;
        let fields = all.as_object_mut()?;
        for (key, value) in patch.as_object()? {
            *fields.get_mut(key)? = value.clone();
        }
        let mut new: Self = serde_json::from_value(all).ok()?;
        let numbers = [new.gain_db, new.voice_pitch, new.voice_formant, new.voice_intensity];
        if !numbers.iter().all(|n| n.is_finite())
            || new.output_device.as_ref().is_some_and(|d| d.len() > 1000)
        {
            return None;
        }
        new.gain_db = new.gain_db.clamp(-20.0, 20.0);
        new.voice_pitch = new.voice_pitch.clamp(-12.0, 12.0);
        new.voice_formant = new.voice_formant.clamp(-6.0, 6.0);
        new.voice_intensity = new.voice_intensity.clamp(0.0, 100.0);
        Some(new)
    }

    pub fn voice_settings(&self) -> VoiceSettings {
        VoiceSettings {
            preset: self.voice,
            pitch: self.voice_pitch,
            formant: self.voice_formant,
            intensity: self.voice_intensity / 100.0,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SavedPhone {
    key: String,
    name: String,
    last_seen: u64,
}

pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: PathBuf) -> io::Result<Self> {
        system::create_private_folder(&folder)?;
        // Voices that version 0.2 downloaded, 20 MB that nothing uses now.
        let _ = std::fs::remove_file(folder.join("frequency-voices-1.safetensors"));
        Ok(Self { folder })
    }

    pub fn settings(&self) -> Settings {
        let Some(mut saved) = self.read::<Value>("settings.json") else { return Settings::default() };
        let before_studio = saved.get("studio").is_none();
        // Version 0.2 had voices that are gone.
        if saved["voice"].as_str().is_some_and(|voice| voice.starts_with("ai_")) {
            saved["voice"] = "natural".into();
        }
        let mut settings: Settings = serde_json::from_value(saved).unwrap_or_default();
        if before_studio {
            // That gain made up for a quiet phone, which `studio` now does better.
            settings.gain_db = 0.0;
        }
        settings
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        self.write("settings.json", &serde_json::to_vec_pretty(settings)?)
    }

    pub fn phones(&self) -> Vec<PairedPhone> {
        let saved: Vec<SavedPhone> = self.read("phones.json").unwrap_or_default();
        saved
            .into_iter()
            .filter_map(|p| {
                Some(PairedPhone { key: decode_key(&p.key)?, name: p.name, last_seen: p.last_seen })
            })
            .collect()
    }

    pub fn save_phones(&self, phones: &[PairedPhone]) -> io::Result<()> {
        let saved: Vec<_> = phones
            .iter()
            .map(|p| SavedPhone { key: encode_key(&p.key), name: p.name.clone(), last_seen: p.last_seen })
            .collect();
        self.write("phones.json", &serde_json::to_vec_pretty(&saved)?)
    }

    /// This PC's key, protected with the person's account. When it cannot be read
    /// any more, a new one is made and the phones have to be paired again.
    pub fn identity(&self) -> Result<Identity, Box<dyn std::error::Error>> {
        let path = self.folder.join("identity.bin");
        match std::fs::read(&path) {
            Ok(sealed) => {
                if let Some(identity) = system::unprotect(&sealed).and_then(|b| Identity::from_bytes(&b)) {
                    return Ok(identity);
                }
                self.save_phones(&[])?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // Do not throw away a key that is only busy or locked for now.
            Err(e) => return Err(e.into()),
        }
        let identity = Identity::generate()?;
        let sealed =
            system::protect(&identity.to_bytes()[..]).ok_or("the system could not protect the key")?;
        self.write("identity.bin", &sealed)?;
        Ok(identity)
    }

    /// The person already let phones through the firewall from here.
    #[cfg(target_os = "linux")]
    pub fn firewall_open(&self) -> bool {
        self.folder.join("firewall-open").exists()
    }

    #[cfg(target_os = "linux")]
    pub fn save_firewall_open(&self) -> io::Result<()> {
        self.write("firewall-open", b"")
    }

    fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Option<T> {
        let path = self.folder.join(name);
        let bytes = std::fs::read(&path).ok()?;
        let parsed = serde_json::from_slice(&bytes).ok();
        if parsed.is_none() {
            // Keep the damaged file for whoever wants to look at it.
            let _ = std::fs::rename(&path, path.with_extension("damaged"));
        }
        parsed
    }

    /// Writes next to the file and then replaces it, so a power cut cannot
    /// leave half of it.
    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.folder.join(name);
        let temporary = path.with_extension("new");
        system::write_private_file(&temporary, bytes)?;
        std::fs::rename(&temporary, &path)
    }
}

pub fn recording_path(folder: &Path) -> PathBuf {
    let time = system::local_time();
    let mut path = folder.join(format!("Frequency {time}.wav"));
    let mut number = 2;
    while path.exists() {
        path = folder.join(format!("Frequency {time} ({number}).wav"));
        number += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patches_are_checked() {
        let base = Settings::default();
        let new = base.patched(&json!({"gain_db": 6, "buffer": "low", "output_device": "x"})).unwrap();
        assert_eq!((new.gain_db, new.buffer, new.output_device.as_deref()), (6.0, Buffer::Low, Some("x")));
        assert_eq!(new.patched(&json!({"output_device": null})).unwrap().output_device, None);
        assert_eq!(base.patched(&json!({"gain_db": 900})).unwrap().gain_db, 20.0);
        let new =
            base.patched(&json!({"voice": "robot", "voice_pitch": -99, "voice_intensity": 50})).unwrap();
        assert_eq!((new.voice, new.voice_pitch, new.voice_intensity), (Preset::Robot, -12.0, 50.0));
        assert_eq!(base.patched(&json!({"voice": "ai_girl"})), None);
        assert_eq!(base.patched(&json!({"voice": "somebody"})), None);
        for bad in
            [json!({"nope": 1}), json!({"buffer": "huge"}), json!({"gain_db": "x"}), json!([]), json!(null)]
        {
            assert_eq!(base.patched(&bad), None, "{bad}");
        }
    }

    #[test]
    fn settings_of_an_older_version_are_kept() {
        let old: Settings = serde_json::from_value(json!({"gain_db": 4.0, "lang": "es"})).unwrap();
        assert_eq!(old, Settings { gain_db: 4.0, lang: Lang::Es, ..Settings::default() });
    }

    #[test]
    fn everything_survives_a_restart() {
        let folder = std::env::temp_dir().join(format!("frequency-store-{}", std::process::id()));
        let store = Store::new(folder.clone()).unwrap();
        assert_eq!(store.settings(), Settings::default());
        let settings = Settings { gain_db: 3.0, lang: Lang::Es, ..Settings::default() };
        store.save_settings(&settings).unwrap();
        store.save_settings(&settings).unwrap();
        assert_eq!(store.settings(), settings);

        let identity = store.identity().unwrap();
        assert_eq!(store.identity().unwrap().public, identity.public);
        #[cfg(windows)]
        {
            let sealed = std::fs::read(folder.join("identity.bin")).unwrap();
            let private = &identity.to_bytes()[..32];
            assert!(!sealed.windows(32).any(|w| w == private), "the key is not in the clear");
        }

        let phones = vec![PairedPhone { key: [7; 32], name: "Ñandú".into(), last_seen: 5 }];
        store.save_phones(&phones).unwrap();
        assert_eq!(store.phones(), phones);

        std::fs::write(folder.join("settings.json"), r#"{"gain_db": 10, "lang": "es", "voice": "ai_girl"}"#)
            .unwrap();
        assert_eq!(store.settings(), Settings { lang: Lang::Es, ..Settings::default() }, "from version 0.2");
        std::fs::write(folder.join("settings.json"), "{broken").unwrap();
        assert_eq!(store.settings(), Settings::default());
        std::fs::write(folder.join("identity.bin"), "broken").unwrap();
        assert_ne!(store.identity().unwrap().public, identity.public);
        assert!(store.phones().is_empty(), "a new key means pairing again");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
