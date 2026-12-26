//! The name of VB-CABLE's microphone, the one people pick in Discord or OBS.
//!
//! Only the first half of the name changes ("CABLE Output"), as the Sound
//! control panel allows by hand. The half in brackets is the driver's.

use crate::system;
use std::mem::ManuallyDrop;
use std::time::Duration;
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName, PKEY_Device_MatchingDeviceId,
    PKEY_DeviceInterface_FriendlyName,
};
use windows::Win32::Foundation::{E_FAIL, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_NOTPRESENT, DEVICE_STATEMASK_ALL, IMMDeviceEnumerator,
    MMDeviceEnumerator, eCapture,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantToStringAlloc,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    STGM_READ, STGM_READWRITE,
};
use windows::Win32::System::Variant::{VT_EMPTY, VT_LPWSTR};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::core::{HSTRING, PWSTR};

const OUR_NAME: &str = "Frequency";
/// From VB-CABLE's .inf file, for when the name it had is not known.
const ORIGINAL_NAME: &str = "CABLE Output";
const ADAPTER: &str = "VB-Audio Virtual Cable";
const HARDWARE_ID: &str = "VBAudioVACWDM";

/// Makes the program do one of the tasks below and end, with no window.
const ARGUMENT: &str = "--microphone-name=";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Task {
    Rename,
    Restore,
    /// Like `Restore`, but leaves alone a name that Frequency did not set.
    Uninstall,
}

impl Task {
    const ALL: [(Self, &str); 3] =
        [(Self::Rename, "frequency"), (Self::Restore, "original"), (Self::Uninstall, "uninstall")];

    pub fn argument(self) -> String {
        let word = Self::ALL.iter().find(|(task, _)| *task == self).map_or("", |(_, word)| word);
        format!("{ARGUMENT}{word}")
    }

    /// `None` when the program was started for its usual purpose.
    pub fn from_arguments(mut arguments: impl Iterator<Item = String>) -> Option<Self> {
        let word = arguments.find_map(|a| a.strip_prefix(ARGUMENT).map(str::to_owned))?;
        Self::ALL.iter().find(|(_, known)| *known == word).map(|(task, _)| *task)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Problem {
    /// VB-CABLE's microphone is not there (yet).
    Missing,
    Failed,
}

impl Problem {
    pub fn exit_code(self) -> u32 {
        match self {
            Self::Failed => 1,
            Self::Missing => 2,
        }
    }
}

/// VB-CABLE's microphone as other programs show it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CableMic {
    pub name: String,
    pub renamed: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Endpoint {
    id: String,
    /// "CABLE Output": the part that can be changed.
    description: String,
    /// "CABLE Output (VB-Audio Virtual Cable)"
    full_name: String,
    /// The driver's name for the device: "VB-Audio Virtual Cable".
    adapter: String,
    /// Not every version of Windows may keep it here.
    hardware_id: Option<String>,
    state: DEVICE_STATE,
}

impl Endpoint {
    /// VB-Audio has more cables, with other adapter names.
    fn is_cable(&self) -> bool {
        // Windows puts "2- " in front when a device was installed again.
        let adapter = match self.adapter.split_once("- ") {
            Some((number, rest)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => rest,
            _ => &self.adapter,
        };
        adapter == ADAPTER && self.hardware_id.as_ref().is_none_or(|id| id.eq_ignore_ascii_case(HARDWARE_ID))
    }
}

/// What the tasks need from Windows.
trait Microphones {
    fn list(&self) -> Option<Vec<Endpoint>>;
    fn set_description(&mut self, id: &str, name: &str) -> bool;
    /// The name an endpoint had before Frequency changed it.
    fn original(&self, id: &str) -> Option<String>;
    fn remember(&mut self, id: &str, name: &str) -> bool;
    fn forget(&mut self, id: &str);
    fn forget_all(&mut self);
}

/// The microphone in use. Windows also remembers those of past installations.
fn choose(endpoints: &[Endpoint]) -> Option<&Endpoint> {
    endpoints
        .iter()
        .filter(|e| e.is_cable() && e.state != DEVICE_STATE_NOTPRESENT)
        .min_by_key(|e| e.state != DEVICE_STATE_ACTIVE)
}

fn perform(task: Task, windows: &mut impl Microphones) -> Result<(), Problem> {
    let endpoints = windows.list().ok_or(Problem::Failed)?;
    match task {
        Task::Rename => {
            let endpoint = choose(&endpoints).ok_or(Problem::Missing)?;
            if endpoint.description == OUR_NAME {
                return Ok(());
            }
            // First the note, so that no change is left without its way back.
            if !windows.remember(&endpoint.id, &endpoint.description) {
                return Err(Problem::Failed);
            }
            if !windows.set_description(&endpoint.id, OUR_NAME) {
                windows.forget(&endpoint.id);
                return Err(Problem::Failed);
            }
            Ok(())
        }
        Task::Restore => {
            let endpoint = choose(&endpoints).ok_or(Problem::Missing)?;
            // Somebody may have given it another name since then.
            if endpoint.description == OUR_NAME {
                let name = windows.original(&endpoint.id).unwrap_or_else(|| ORIGINAL_NAME.into());
                if !windows.set_description(&endpoint.id, &name) {
                    return Err(Problem::Failed);
                }
            }
            windows.forget(&endpoint.id);
            Ok(())
        }
        Task::Uninstall => {
            let mut result = Ok(());
            for endpoint in endpoints.iter().filter(|e| e.is_cable() && e.description == OUR_NAME) {
                let Some(name) = windows.original(&endpoint.id) else { continue };
                if !windows.set_description(&endpoint.id, &name) {
                    result = Err(Problem::Failed);
                }
            }
            windows.forget_all();
            result
        }
    }
}

/// Runs a task, which needs administrator rights, and returns the exit code.
pub fn run(task: Task) -> u32 {
    let (tell, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut result = perform(task, &mut Windows);
        // Right after installing the driver, Windows takes a moment to add it.
        for _ in 0..5 {
            if task != Task::Rename || result != Err(Problem::Missing) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
            result = perform(task, &mut Windows);
        }
        let _ = tell.send(result);
    });
    // The installer waits for this, so it has to end even if Windows hangs.
    match done.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok(())) => 0,
        Ok(Err(problem)) => problem.exit_code(),
        Err(_) => Problem::Failed.exit_code(),
    }
}

/// Needs no special rights.
pub fn microphone() -> Option<CableMic> {
    let endpoints = Windows.list()?;
    let endpoint = choose(&endpoints)?;
    Some(CableMic { name: endpoint.full_name.clone(), renamed: endpoint.description == OUR_NAME })
}

struct Windows;

impl Microphones for Windows {
    fn list(&self) -> Option<Vec<Endpoint>> {
        let _com = Com::start();
        list().ok()
    }

    fn set_description(&mut self, id: &str, name: &str) -> bool {
        let _com = Com::start();
        set_description(id, name).is_ok()
    }

    fn original(&self, id: &str) -> Option<String> {
        system::original_name(id)
    }

    fn remember(&mut self, id: &str, name: &str) -> bool {
        system::save_original_name(id, name)
    }

    fn forget(&mut self, id: &str) {
        system::delete_original_name(id);
    }

    fn forget_all(&mut self) {
        system::delete_original_names();
    }
}

/// COM on this thread, until it is dropped.
struct Com(bool);

impl Com {
    fn start() -> Self {
        // SAFETY: no pointers. A thread already set up in another way also works.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful call in `start`.
            unsafe { CoUninitialize() };
        }
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    // SAFETY: the callers have started COM on this thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn list() -> windows::core::Result<Vec<Endpoint>> {
    // SAFETY: plain COM calls on objects that live until the end of the block.
    unsafe {
        let devices = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE(DEVICE_STATEMASK_ALL))?;
        let endpoint = |index| {
            let device = devices.Item(index).ok()?;
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let description = read(&store, &PKEY_Device_DeviceDesc)?;
            let adapter = read(&store, &PKEY_DeviceInterface_FriendlyName)?;
            Some(Endpoint {
                id: take(device.GetId().ok()?),
                full_name: read(&store, &PKEY_Device_FriendlyName)
                    .unwrap_or_else(|| format!("{description} ({adapter})")),
                hardware_id: read(&store, &PKEY_Device_MatchingDeviceId),
                state: device.GetState().ok()?,
                description,
                adapter,
            })
        };
        // One broken device does not hide the rest.
        Ok((0..devices.GetCount()?).filter_map(endpoint).collect())
    }
}

/// Windows lets administrators open the store for writing.
fn set_description(id: &str, name: &str) -> windows::core::Result<()> {
    let text = HSTRING::from(name);
    // Never dropped, since that would free `text` a second time. The pointer is
    // mutable only because of the type: nothing writes through it.
    let value = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_LPWSTR,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 { pwszVal: PWSTR(text.as_ptr().cast_mut()) },
            }),
        },
    });
    // SAFETY: `value` points to `text`, which outlives the calls.
    unsafe {
        let device = enumerator()?.GetDevice(&HSTRING::from(id))?;
        let store = device.OpenPropertyStore(STGM_READWRITE)?;
        store.SetValue(&PKEY_Device_DeviceDesc, &*value)?;
        store.Commit()?;
        drop(store);
        // Trust what can be read back, not the lack of an error.
        let store = device.OpenPropertyStore(STGM_READ)?;
        if read(&store, &PKEY_Device_DeviceDesc).as_deref() == Some(name) {
            Ok(())
        } else {
            Err(E_FAIL.into())
        }
    }
}

fn read(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: valid pointers; the text Windows returns is copied and freed.
    unsafe {
        let value = store.GetValue(key).ok()?;
        if value.Anonymous.Anonymous.vt == VT_EMPTY {
            return None;
        }
        Some(take(PropVariantToStringAlloc(&value).ok()?)).filter(|text| !text.is_empty())
    }
}

/// Copies a text that Windows allocated and frees it.
///
/// # Safety
/// `text` is a valid string from the COM allocator, not used afterwards.
unsafe fn take(text: PWSTR) -> String {
    // SAFETY: promised by the caller.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use windows::Win32::Media::Audio::{DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED};

    #[derive(Default)]
    struct Fake {
        endpoints: Vec<Endpoint>,
        originals: BTreeMap<String, String>,
        read_only: bool,
        broken: bool,
    }

    impl Microphones for Fake {
        fn list(&self) -> Option<Vec<Endpoint>> {
            (!self.broken).then(|| self.endpoints.clone())
        }
        fn set_description(&mut self, id: &str, name: &str) -> bool {
            if !self.read_only {
                self.endpoints.iter_mut().find(|e| e.id == id).unwrap().description = name.into();
            }
            !self.read_only
        }
        fn original(&self, id: &str) -> Option<String> {
            self.originals.get(id).cloned()
        }
        fn remember(&mut self, id: &str, name: &str) -> bool {
            self.originals.insert(id.into(), name.into());
            true
        }
        fn forget(&mut self, id: &str) {
            self.originals.remove(id);
        }
        fn forget_all(&mut self) {
            self.originals.clear();
        }
    }

    fn endpoint(id: &str, description: &str, adapter: &str, hardware_id: Option<&str>) -> Endpoint {
        Endpoint {
            id: id.into(),
            description: description.into(),
            full_name: format!("{description} ({adapter})"),
            adapter: adapter.into(),
            hardware_id: hardware_id.map(Into::into),
            state: DEVICE_STATE_ACTIVE,
        }
    }

    fn cable(id: &str) -> Endpoint {
        endpoint(id, ORIGINAL_NAME, ADAPTER, Some(HARDWARE_ID))
    }

    fn names(fake: &Fake) -> Vec<&str> {
        fake.endpoints.iter().map(|e| e.description.as_str()).collect()
    }

    #[test]
    fn only_vb_cable_is_recognised() {
        for good in [
            cable("a"),
            endpoint("a", "CABLE Output", ADAPTER, None),
            endpoint("a", "Whatever", "2- VB-Audio Virtual Cable", Some("vbaudiovacwdm")),
        ] {
            assert!(good.is_cable(), "{good:?}");
        }
        for bad in [
            endpoint("a", "CABLE-A Output", "VB-Audio Cable A", None),
            endpoint("a", "Hi-Fi Cable Output", "VB-Audio Hi-Fi Cable", None),
            endpoint("a", "Voicemeeter Out B1", "VB-Audio Voicemeeter VAIO", None),
            endpoint("a", "CABLE Output", "x- VB-Audio Virtual Cable", None),
            endpoint("a", "CABLE Output", "VB-Audio Virtual Cable Pro", None),
            endpoint("a", "CABLE Output", ADAPTER, Some("SomethingElse")),
            endpoint("a", "CABLE Output", "WO Mic Device", Some(r"Root\WOMic")),
            endpoint("a", "VB-Audio Virtual Cable", "High Definition Audio Device", None),
        ] {
            assert!(!bad.is_cable(), "{bad:?}");
        }
    }

    #[test]
    fn the_microphone_in_use_comes_first() {
        let with = |id: &str, state| Endpoint { state, ..cable(id) };
        let old = with("old", DEVICE_STATE_NOTPRESENT);
        let disabled = with("disabled", DEVICE_STATE_DISABLED);
        let unplugged = with("unplugged", DEVICE_STATE_UNPLUGGED);
        assert_eq!(choose(std::slice::from_ref(&old)), None);
        assert_eq!(choose(&[old.clone(), disabled.clone()]), Some(&disabled));
        assert_eq!(choose(&[old, disabled, unplugged, cable("on")]).unwrap().id, "on");
    }

    #[test]
    fn renames_and_restores_only_the_cable() {
        let mut fake = Fake {
            endpoints: vec![
                endpoint("mic", "Micrófono", "WO Mic Device", Some(r"Root\WOMic")),
                endpoint("cable", "Mi micrófono", ADAPTER, None),
                endpoint("a", "CABLE-A Output", "VB-Audio Cable A", None),
            ],
            ..Fake::default()
        };
        // Twice: the second one must not take "Frequency" for the original.
        for _ in 0..2 {
            assert_eq!(perform(Task::Rename, &mut fake), Ok(()));
            assert_eq!(names(&fake), ["Micrófono", "Frequency", "CABLE-A Output"]);
        }
        assert_eq!(perform(Task::Restore, &mut fake), Ok(()));
        assert_eq!(names(&fake), ["Micrófono", "Mi micrófono", "CABLE-A Output"]);
        assert!(fake.originals.is_empty());
    }

    #[test]
    fn respects_names_it_did_not_set() {
        let mut fake = Fake { endpoints: vec![cable("cable")], ..Fake::default() };
        fake.endpoints[0].description = OUR_NAME.into();
        assert_eq!(perform(Task::Uninstall, &mut fake), Ok(()));
        assert_eq!(names(&fake), [OUR_NAME], "typed by hand, so it stays");
        assert_eq!(perform(Task::Restore, &mut fake), Ok(()));
        assert_eq!(names(&fake), [ORIGINAL_NAME], "asked for with the button");

        perform(Task::Rename, &mut fake).unwrap();
        fake.endpoints[0].description = "Podcast".into();
        assert_eq!(perform(Task::Restore, &mut fake), Ok(()));
        assert_eq!(names(&fake), ["Podcast"]);
    }

    #[test]
    fn uninstalling_restores_even_a_device_that_is_gone() {
        let mut fake = Fake { endpoints: vec![cable("cable")], ..Fake::default() };
        perform(Task::Rename, &mut fake).unwrap();
        fake.endpoints[0].state = DEVICE_STATE_NOTPRESENT;
        assert_eq!(perform(Task::Uninstall, &mut fake), Ok(()));
        assert_eq!(names(&fake), [ORIGINAL_NAME]);
        assert!(fake.originals.is_empty());
        assert_eq!(perform(Task::Uninstall, &mut Fake::default()), Ok(()));
    }

    #[test]
    fn problems_leave_everything_as_it_was() {
        for task in [Task::Rename, Task::Restore] {
            assert_eq!(perform(task, &mut Fake::default()), Err(Problem::Missing));
            assert_eq!(perform(task, &mut Fake { broken: true, ..Fake::default() }), Err(Problem::Failed));
        }
        let mut fake = Fake { endpoints: vec![cable("cable")], read_only: true, ..Fake::default() };
        assert_eq!(perform(Task::Rename, &mut fake), Err(Problem::Failed));
        assert_eq!(names(&fake), [ORIGINAL_NAME]);
        assert!(fake.originals.is_empty());
    }

    #[test]
    fn the_installer_uses_the_same_arguments() {
        let hooks = include_str!("../installer/hooks.nsh");
        for (task, _) in Task::ALL {
            let argument = task.argument();
            assert_eq!(Task::from_arguments(["x".into(), argument.clone()].into_iter()), Some(task));
            // Only the button in Settings asks for `Restore`.
            assert_eq!(hooks.contains(&argument), task != Task::Restore, "{argument}");
        }
        assert_eq!(Task::from_arguments(["--hidden".into()].into_iter()), None);
        assert_eq!(Task::from_arguments(["--microphone-name=x".into()].into_iter()), None);
    }

    /// Only reads. On a PC without microphones the list is empty.
    #[test]
    fn reads_the_real_microphones() {
        for endpoint in Windows.list().unwrap_or_default() {
            println!("{} {endpoint:?}", endpoint.is_cable());
            assert!(!endpoint.id.is_empty() && endpoint.full_name.starts_with(&endpoint.description));
        }
        println!("{:?}", microphone());
    }
}
