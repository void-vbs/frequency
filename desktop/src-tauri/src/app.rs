//! The state of the program and everything that changes it.

use crate::cable::{self, CableMic};
use crate::settings::{Settings, Store, recording_path};
use crate::sound::{self, OutputDevice, Playing};
use crate::system::{self, Elevated};
use crate::voices;
use frequency_core::DEFAULT_PORT;
use frequency_core::audio::voice::neural_supported;
use frequency_core::receiver::{Event, Phase, Receiver, ReceiverConfig, Snapshot, StartError, default_bind};
use serde::Serialize;
use serde_json::{Value, json};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

/// How long the device stays open after the phone leaves.
const LINGER: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(3);
/// Bytes of a recording the interface may load to play it, about five minutes.
const LONGEST_PLAYED: u64 = 45_000_000;

/// A code from docs/ARCHITECTURE.md that the interface turns into words.
pub type Failure = &'static str;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppState {
    status: &'static str,
    error: Option<&'static str>,
    version: &'static str,
    pc_name: String,
    phone: Option<Phone>,
    pub muted: bool,
    recording: bool,
    cable_installed: bool,
    cable_mic: Option<CableMic>,
    stats: Option<Stats>,
    ai: Ai,
    settings: Settings,
    paired: Vec<Paired>,
    output_devices: Vec<OutputDevice>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Phone {
    id: String,
    name: String,
    battery: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Stats {
    latency_ms: f32,
    loss_pct: f32,
    jitter_ms: f32,
}

/// The voices of the neural network.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Ai {
    status: &'static str,
    /// Percent downloaded.
    progress: u8,
    too_slow: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Paired {
    id: String,
    name: String,
    last_seen: u64,
}

#[derive(Serialize)]
pub struct Pairing {
    qr_svg: String,
    uri: String,
    expires_in: u64,
}

impl AppState {
    pub fn connected(&self) -> bool {
        self.stats.is_some()
    }
}

pub struct App {
    handle: AppHandle,
    store: Store,
    pc_name: String,
    recordings: PathBuf,
    receiver: OnceLock<Receiver>,
    inner: Mutex<Inner>,
    installing_cable: AtomicBool,
    renaming_cable: AtomicBool,
    /// Whether the file with the neural voices is here, and in use.
    voices_present: AtomicBool,
    voices_loaded: Mutex<bool>,
    cancel_download: AtomicBool,
    quitting: AtomicBool,
}

struct Inner {
    settings: Settings,
    devices: Vec<OutputDevice>,
    cable_mic: Option<CableMic>,
    /// Problem with the network or the program itself.
    fatal: Option<&'static str>,
    device_failed: bool,
    recording: bool,
    /// The last finished one, to listen to it.
    recorded: Option<PathBuf>,
    /// Percent of the voices, while they are downloaded.
    downloading: Option<u8>,
    last_state: Option<AppState>,
}

impl App {
    pub fn new(handle: AppHandle) -> Result<Arc<Self>, Box<dyn std::error::Error>> {
        let store = Store::new(handle.path().app_data_dir()?)?;
        let recordings = handle.path().audio_dir().or_else(|_| handle.path().document_dir())?;
        let settings = store.settings();
        Ok(Arc::new(Self {
            pc_name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()),
            recordings: recordings.join("Frequency"),
            receiver: OnceLock::new(),
            inner: Mutex::new(Inner {
                settings,
                devices: Vec::new(),
                cable_mic: None,
                fatal: None,
                device_failed: false,
                recording: false,
                recorded: None,
                downloading: None,
                last_state: None,
            }),
            installing_cable: AtomicBool::new(false),
            renaming_cable: AtomicBool::new(false),
            voices_present: AtomicBool::new(voices::present(store.folder())),
            voices_loaded: Mutex::new(false),
            cancel_download: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            handle,
            store,
        }))
    }

    pub fn run(self: &Arc<Self>) {
        let app = self.clone();
        let sound = move || app.run_sound();
        let app = self.clone();
        let reports = move || app.run_reports();
        for (name, run) in [
            ("frequency-output", Box::new(sound) as Box<dyn FnOnce() + Send>),
            ("frequency-reports", Box::new(reports)),
        ] {
            if thread::Builder::new().name(name.into()).spawn(run).is_err() {
                self.lock().fatal = Some("internal");
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    // --- Starting and watching ---

    fn start_receiver(self: &Arc<Self>) {
        let identity = match self.store.identity() {
            Ok(identity) => identity,
            Err(_) => return self.lock().fatal = Some("internal"),
        };
        // Telling the tray waits for the main thread and saving waits for the
        // disk. Neither may hold up the network and audio threads.
        let (tell, events) = mpsc::channel();
        // Weak, since the receiver lives inside the app.
        let app = Arc::downgrade(self);
        let handler = thread::Builder::new().name("frequency-events".into()).spawn(move || {
            for event in events {
                let Some(app) = app.upgrade() else { return };
                app.on_event(event);
            }
        });
        if handler.is_err() {
            return self.lock().fatal = Some("internal");
        }
        let result = Receiver::start(ReceiverConfig {
            identity,
            name: self.pc_name.clone(),
            phones: self.store.phones(),
            bind: address(),
            on_event: Arc::new(move |event| {
                let _ = tell.send(event);
            }),
            on_thread_start: Some(Arc::new(system::prioritize_thread)),
        });
        match result {
            Ok(receiver) => {
                let settings = {
                    let mut inner = self.lock();
                    inner.fatal = None;
                    inner.settings.clone()
                };
                apply(&receiver, &settings);
                let _ = self.receiver.set(receiver);
                self.load_voices(&settings);
            }
            Err(StartError::PortInUse) => self.lock().fatal = Some("port_in_use"),
            Err(StartError::Io(_)) => self.lock().fatal = Some("internal"),
        }
    }

    fn on_event(&self, event: Event) {
        match event {
            Event::Changed => {}
            Event::Paired(phone) => {
                let _ = self.handle.emit("paired", json!({"id": phone.id(), "name": phone.name}));
            }
            Event::PhonesChanged(phones) => {
                let _ = self.store.save_phones(&phones);
            }
            Event::RecordingFailed => self.lock().recording = false,
        }
        self.publish();
    }

    /// Keeps the right device open while a phone is connected.
    fn run_sound(self: Arc<Self>) {
        let mut playing: Option<Playing> = None;
        let mut needed_at: Option<Instant> = None;
        let mut next_try = Instant::now();
        while !self.quitting.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(100));
            let now = Instant::now();
            let due = now >= next_try;
            if due {
                next_try = now + RETRY;
            }
            let Some(receiver) = self.receiver.get() else {
                if due {
                    self.refresh_devices();
                    self.start_receiver();
                    self.publish();
                }
                continue;
            };

            if playing.as_ref().is_some_and(Playing::failed) {
                playing = None;
                receiver.close_output();
                self.refresh_devices();
            }
            if receiver.snapshot().phase == Phase::Connected {
                needed_at = Some(now);
            }
            let needed = needed_at.is_some_and(|at| now.duration_since(at) < LINGER);

            let target = {
                let inner = self.lock();
                sound::choose(&inner.devices, inner.settings.output_device.as_deref()).map(|d| d.id.clone())
            };
            match (&playing, target) {
                (Some(_), _) if !needed => {
                    playing = None;
                    receiver.close_output();
                }
                (Some(open), Some(target)) if open.id == target => {}
                (Some(_), None) => {
                    playing = None;
                    receiver.close_output();
                }
                (_, Some(target)) if needed => {
                    // A device that just failed gets a pause; a new one does not.
                    if due || !self.lock().device_failed {
                        drop(playing.take());
                        let result = Playing::start(&target, receiver);
                        self.lock().device_failed = result.is_err();
                        playing = match result {
                            Ok(new) => Some(new),
                            Err(_) => {
                                receiver.close_output();
                                self.refresh_devices();
                                None
                            }
                        };
                        self.publish();
                    }
                }
                // Nobody needs it now, so the last failure is old news.
                (None, Some(_)) if self.lock().device_failed => {
                    self.lock().device_failed = false;
                    self.publish();
                }
                // Look for a cable that was just installed or a device that came back.
                (None, None) if due => self.refresh_devices(),
                _ => {}
            }
        }
    }

    /// Sends levels 20 times a second and the statistics every second.
    fn run_reports(self: Arc<Self>) {
        let mut visible = false;
        let mut quiet = true;
        for tick in 0_u64.. {
            thread::sleep(Duration::from_millis(50));
            if self.quitting.load(Ordering::Relaxed) {
                return;
            }
            if tick % 5 == 0 {
                visible = self
                    .handle
                    .get_webview_window("main")
                    .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false));
            }
            let Some(receiver) = self.receiver.get() else { continue };
            if tick % 20 == 0 {
                self.publish();
            }
            if !visible {
                continue;
            }
            // The name can also be changed in Windows.
            if tick % 100 == 0 {
                self.refresh_cable_mic();
            }
            let snapshot = receiver.snapshot();
            let connected = snapshot.phase == Phase::Connected;
            // One last event with silence when the phone leaves.
            if connected || !quiet {
                let levels = if connected { snapshot.levels } else { Default::default() };
                let _ = self.handle.emit(
                    "levels",
                    json!({"peak_db": levels.peak_db, "rms_db": levels.rms_db, "clipping": levels.clipping}),
                );
            }
            quiet = !connected;
        }
    }

    // --- State ---

    pub fn state(&self) -> AppState {
        let snapshot = self.receiver.get().map(Receiver::snapshot);
        let phones = self.receiver.get().map(Receiver::phones).unwrap_or_default();
        let inner = self.lock();
        let (status, error) = status(&inner, snapshot.as_ref());
        let round = |v: f32| (v * 10.0).round() / 10.0;
        AppState {
            status,
            error,
            version: env!("CARGO_PKG_VERSION"),
            pc_name: self.pc_name.clone(),
            muted: snapshot.as_ref().is_some_and(|s| s.muted),
            recording: inner.recording,
            cable_installed: inner.devices.iter().any(|d| d.is_cable),
            cable_mic: inner.cable_mic.clone(),
            ai: Ai {
                status: match inner.downloading {
                    _ if !neural_supported() => "unsupported",
                    Some(_) => "downloading",
                    None if self.voices_present.load(Ordering::Relaxed) => "ready",
                    None => "missing",
                },
                progress: inner.downloading.unwrap_or(0),
                too_slow: snapshot.as_ref().is_some_and(|s| s.voice_too_slow),
            },
            stats: snapshot.as_ref().and_then(|s| {
                let stats = s.stats?;
                Some(Stats {
                    latency_ms: s.latency_ms.round(),
                    loss_pct: round(stats.loss_pct),
                    jitter_ms: round(stats.jitter_ms),
                })
            }),
            phone: snapshot.and_then(|s| s.phone).map(|p| Phone {
                id: p.id,
                name: p.name,
                battery: p.battery,
            }),
            settings: inner.settings.clone(),
            paired: phones
                .into_iter()
                .map(|p| Paired { id: p.id(), name: p.name, last_seen: p.last_seen })
                .collect(),
            output_devices: inner.devices.clone(),
        }
    }

    /// Tells the interface and the tray, if anything changed.
    pub fn publish(&self) {
        let state = self.state();
        {
            let mut inner = self.lock();
            if inner.last_state.as_ref() == Some(&state) {
                return;
            }
            inner.last_state = Some(state.clone());
        }
        let _ = self.handle.emit("state", &state);
        crate::tray::update(&self.handle, &state, self.spanish());
    }

    pub fn spanish(&self) -> bool {
        use crate::settings::Lang;
        match self.lock().settings.lang {
            Lang::Es => true,
            Lang::En => false,
            Lang::Auto => system::windows_is_in_spanish(),
        }
    }

    pub fn close_to_tray(&self) -> bool {
        self.lock().settings.close_to_tray
    }

    // --- What the interface can ask for ---

    fn receiver(&self, failure: Failure) -> Result<&Receiver, Failure> {
        self.receiver.get().ok_or(failure)
    }

    pub fn update_settings(&self, patch: &Value) -> Result<(), Failure> {
        let (old, new) = {
            let inner = self.lock();
            (inner.settings.clone(), inner.settings.patched(patch).ok_or("bad_settings")?)
        };
        if new.autostart != old.autostart {
            let autostart = self.handle.autolaunch();
            let result = if new.autostart { autostart.enable() } else { autostart.disable() };
            // Disabling fails when Windows had already removed the entry.
            if result.is_err() && new.autostart {
                return Err("save_failed");
            }
        }
        self.store.save_settings(&new).map_err(|_| "save_failed")?;
        if let Some(receiver) = self.receiver.get() {
            apply(receiver, &new);
        }
        self.load_voices(&new);
        {
            let mut inner = self.lock();
            if new.output_device != old.output_device {
                inner.device_failed = false;
            }
            inner.settings = new;
        }
        self.publish();
        Ok(())
    }

    pub fn start_pairing(&self) -> Result<Pairing, Failure> {
        let receiver = self.receiver("pairing_unavailable")?;
        let offer = receiver.begin_pairing();
        // Without a network the code would have no address, and phones reject it.
        if offer.uri.hosts.is_empty() {
            receiver.cancel_pairing();
            return Err("pairing_unavailable");
        }
        let uri = offer.uri.to_string();
        let code =
            qrcode::QrCode::with_error_correction_level(&uri, qrcode::EcLevel::M).map_err(|_| "internal")?;
        // Always dark on white: many scanners fail with inverted codes.
        let qr_svg = code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(240, 240)
            .dark_color(qrcode::render::svg::Color("#000000"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build();
        Ok(Pairing { qr_svg, uri, expires_in: offer.expires_in.as_secs() })
    }

    pub fn cancel_pairing(&self) {
        if let Some(receiver) = self.receiver.get() {
            receiver.cancel_pairing();
        }
    }

    pub fn set_muted(&self, muted: bool) -> Result<(), Failure> {
        self.receiver("internal")?.set_muted(muted);
        Ok(())
    }

    pub fn disconnect(&self) {
        if let Some(receiver) = self.receiver.get() {
            receiver.disconnect();
        }
    }

    pub fn forget_phone(&self, id: &str) -> Result<(), Failure> {
        if self.receiver("phone_not_found")?.forget(id) { Ok(()) } else { Err("phone_not_found") }
    }

    pub fn refresh_devices(&self) {
        let devices = sound::devices();
        self.lock().devices = devices;
        self.refresh_cable_mic();
        self.publish();
    }

    fn refresh_cable_mic(&self) {
        let mic = cable::microphone();
        self.lock().cable_mic = mic;
    }

    pub fn start_recording(&self) -> Result<(), Failure> {
        let receiver = self.receiver("not_connected")?;
        if receiver.snapshot().phase != Phase::Connected {
            return Err("not_connected");
        }
        {
            let mut inner = self.lock();
            if inner.recording {
                return Err("already_recording");
            }
            inner.recording = true;
        }
        let result = std::fs::create_dir_all(&self.recordings)
            .is_ok()
            .then(|| receiver.start_recording(&recording_path(&self.recordings)));
        if !matches!(result, Some(Ok(()))) {
            self.lock().recording = false;
            return Err("recording_failed");
        }
        self.publish();
        Ok(())
    }

    pub fn stop_recording(&self) -> Result<String, Failure> {
        let result = self.receiver.get().and_then(Receiver::stop_recording);
        self.lock().recording = false;
        self.publish();
        match result {
            Some(Ok(path)) => {
                let name = path.to_string_lossy().into_owned();
                self.lock().recorded = Some(path);
                Ok(name)
            }
            Some(Err(_)) => Err("recording_failed"),
            None => Err("not_recording"),
        }
    }

    /// The last recording, whole, for the interface to play it.
    pub fn read_recording(&self) -> Result<Vec<u8>, Failure> {
        let path = self.lock().recorded.clone().ok_or("no_recording")?;
        let size = std::fs::metadata(&path).map_err(|_| "no_recording")?.len();
        if size > LONGEST_PLAYED {
            return Err("recording_too_long");
        }
        std::fs::read(&path).map_err(|_| "no_recording")
    }

    /// Reads the neural voices the first time that one is chosen.
    fn load_voices(&self, settings: &Settings) {
        let Some(receiver) = self.receiver.get().filter(|_| settings.voice.is_neural()) else { return };
        let mut loaded = self.voices_loaded.lock().unwrap_or_else(|e| e.into_inner());
        if *loaded || !self.voices_present.load(Ordering::Relaxed) {
            return;
        }
        if let Some(neural) = voices::load(self.store.folder()) {
            receiver.set_neural(Some(neural));
            *loaded = true;
        } else {
            // Damaged. It can be downloaded again.
            self.voices_present.store(false, Ordering::Relaxed);
        }
    }

    /// Returns when it ends. The progress goes in the state.
    pub fn download_voices(&self) -> Result<(), Failure> {
        {
            let mut inner = self.lock();
            if inner.downloading.is_some() {
                return Err("already_downloading");
            }
            inner.downloading = Some(0);
        }
        self.cancel_download.store(false, Ordering::Relaxed);
        self.publish();
        let result = voices::download(self.store.folder(), |percent| {
            if self.lock().downloading.replace(percent) != Some(percent) {
                self.publish();
            }
            !self.cancel_download.load(Ordering::Relaxed) && !self.quitting.load(Ordering::Relaxed)
        });
        self.voices_present.store(voices::present(self.store.folder()), Ordering::Relaxed);
        let settings = {
            let mut inner = self.lock();
            inner.downloading = None;
            inner.settings.clone()
        };
        // One of them may have been chosen already.
        self.load_voices(&settings);
        self.publish();
        result
    }

    pub fn cancel_voices(&self) {
        self.cancel_download.store(true, Ordering::Relaxed);
    }

    pub fn remove_voices(&self) -> Result<(), Failure> {
        if self.lock().settings.voice.is_neural() {
            self.update_settings(&json!({"voice": "natural"}))?;
        }
        let mut loaded = self.voices_loaded.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(receiver) = self.receiver.get() {
            receiver.set_neural(None);
        }
        *loaded = false;
        let result = voices::remove(self.store.folder());
        self.voices_present.store(voices::present(self.store.folder()), Ordering::Relaxed);
        drop(loaded);
        self.publish();
        result.map_err(|_| "save_failed")
    }

    pub fn open_recordings(&self) -> Result<(), Failure> {
        std::fs::create_dir_all(&self.recordings).map_err(|_| "open_failed")?;
        if system::open(&self.recordings.to_string_lossy()) { Ok(()) } else { Err("open_failed") }
    }

    /// Runs the bundled VB-CABLE setup and waits for its device to appear.
    pub fn install_cable(&self) -> Result<(), Failure> {
        if self.installing_cable.swap(true, Ordering::AcqRel) {
            return Err("cable_failed");
        }
        let result = self.install_cable_now();
        self.installing_cable.store(false, Ordering::Release);
        self.publish();
        result
    }

    fn install_cable_now(&self) -> Result<(), Failure> {
        let folder = self.handle.path().resource_dir().map_err(|_| "cable_not_bundled")?.join("vbcable");
        // Windows' own programs do not understand the \\?\ prefix.
        let folder = folder.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
        let setup = format!(r"{folder}\VBCABLE_Setup_x64.exe");
        if !std::path::Path::new(&setup).exists() {
            return Err("cable_not_bundled");
        }
        // The silent switches are not documented by the vendor, so only the
        // result counts. Without one, the same setup opens with its window.
        for (arguments, minutes) in [("-i -h", 3), ("", 10)] {
            match system::run_elevated(&setup, arguments, &folder, minutes * 60_000) {
                Elevated::Declined => return Err("cable_cancelled"),
                Elevated::Failed | Elevated::Finished(_) => {}
            }
            for _ in 0..10 {
                self.refresh_devices();
                if self.lock().devices.iter().any(|d| d.is_cable) {
                    return Ok(());
                }
                thread::sleep(Duration::from_secs(1));
            }
            if system::cable_driver_registered() {
                return Err("cable_restart_needed");
            }
        }
        Err("cable_failed")
    }

    /// Shows VB-CABLE's microphone as "Frequency" in other programs, or with
    /// the name it had. Windows asks for administrator permission.
    pub fn rename_cable_mic(&self, original: bool) -> Result<(), Failure> {
        if self.renaming_cable.swap(true, Ordering::AcqRel) {
            return Err("cable_name_failed");
        }
        let result = self.rename_cable_mic_now(original);
        self.renaming_cable.store(false, Ordering::Release);
        self.refresh_cable_mic();
        self.publish();
        result
    }

    fn rename_cable_mic_now(&self, original: bool) -> Result<(), Failure> {
        // No permission prompt for something that cannot work.
        if cable::microphone().is_none() {
            return Err("cable_mic_missing");
        }
        let program = std::env::current_exe().map_err(|_| "internal")?;
        let folder = program.parent().ok_or("internal")?;
        let task = if original { cable::Task::Restore } else { cable::Task::Rename };
        let (program, folder) = (program.to_string_lossy(), folder.to_string_lossy());
        match system::run_elevated(&program, &task.argument(), &folder, 30_000) {
            Elevated::Finished(0) => Ok(()),
            Elevated::Finished(code) if code == cable::Problem::Missing.exit_code() => {
                Err("cable_mic_missing")
            }
            Elevated::Declined => Err("cable_cancelled"),
            Elevated::Finished(_) | Elevated::Failed => Err("cable_name_failed"),
        }
    }

    pub fn quit(&self) {
        self.quitting.store(true, Ordering::Relaxed);
        if let Some(receiver) = self.receiver.get() {
            let _ = receiver.stop_recording();
            receiver.shut_down();
        }
        self.handle.exit(0);
    }
}

fn address() -> SocketAddr {
    // For development with the fake phone, without involving the firewall.
    if cfg!(debug_assertions) && std::env::var_os("FREQUENCY_LOOPBACK").is_some() {
        return (Ipv4Addr::LOCALHOST, DEFAULT_PORT).into();
    }
    default_bind(DEFAULT_PORT)
}

fn apply(receiver: &Receiver, settings: &Settings) {
    receiver.set_gain_db(settings.gain_db);
    receiver.set_noise_suppression(settings.noise_suppression);
    receiver.set_studio(settings.studio);
    receiver.set_voice(settings.voice_settings());
    receiver.set_buffer(settings.buffer.into());
}

fn status(inner: &Inner, snapshot: Option<&Snapshot>) -> (&'static str, Option<&'static str>) {
    if let Some(error) = inner.fatal {
        return ("error", Some(error));
    }
    let Some(snapshot) = snapshot else { return ("starting", None) };
    let wanted = inner.settings.output_device.as_deref();
    if sound::choose(&inner.devices, wanted).is_none() {
        return if wanted.is_some() { ("error", Some("device_lost")) } else { ("no_cable", None) };
    }
    if inner.device_failed {
        return ("error", Some("audio_failed"));
    }
    match snapshot.phase {
        Phase::Waiting => ("waiting", None),
        Phase::Connecting => ("connecting", None),
        Phase::Connected => ("connected", None),
    }
}

/// The only addresses the interface can open.
pub fn may_open(url: &str) -> bool {
    const ALLOWED: [&str; 4] = [
        "https://vb-audio.com/Cable/",
        "https://vb-cable.com/",
        "https://www.vb-cable.com/",
        "https://github.com/",
    ];
    let plain = url.chars().all(|c| c.is_ascii_alphanumeric() || "-._~:/?#=&%+".contains(c));
    plain && ALLOWED.iter().any(|a| url.starts_with(a) || url == a.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_addresses_open() {
        // The same addresses as in ui/js/links.js.
        for good in [
            "https://www.vb-cable.com",
            "https://github.com/void-vbs/frequency",
            "https://github.com/void-vbs/frequency/issues",
            "https://github.com/void-vbs/frequency/releases/latest",
        ] {
            assert!(may_open(good), "{good}");
        }
        for bad in [
            "http://github.com/x",
            "https://github.com.evil.com/",
            "https://github.com@evil.com/",
            "file:///C:/Windows/System32/calc.exe",
            "C:\\Windows\\System32\\calc.exe",
            "https://github.com/\" & calc",
            "",
        ] {
            assert!(!may_open(bad), "{bad}");
        }
    }

    #[test]
    fn status_tells_the_most_important_thing() {
        let mut inner = Inner {
            settings: Settings::default(),
            devices: vec![],
            cable_mic: None,
            fatal: None,
            device_failed: false,
            recording: false,
            recorded: None,
            downloading: None,
            last_state: None,
        };
        let snapshot = Snapshot {
            phase: Phase::Connected,
            phone: None,
            voice_too_slow: false,
            muted: false,
            stats: None,
            latency_ms: 0.0,
            levels: Default::default(),
        };
        assert_eq!(status(&inner, None), ("starting", None));
        assert_eq!(status(&inner, Some(&snapshot)), ("no_cable", None));
        inner.settings.output_device = Some("gone".into());
        assert_eq!(status(&inner, Some(&snapshot)), ("error", Some("device_lost")));
        inner.settings.output_device = None;
        inner.devices = vec![OutputDevice { id: "c".into(), name: "CABLE Input".into(), is_cable: true }];
        assert_eq!(status(&inner, Some(&snapshot)), ("connected", None));
        inner.device_failed = true;
        assert_eq!(status(&inner, Some(&snapshot)), ("error", Some("audio_failed")));
        inner.fatal = Some("port_in_use");
        assert_eq!(status(&inner, Some(&snapshot)), ("error", Some("port_in_use")));
    }
}
