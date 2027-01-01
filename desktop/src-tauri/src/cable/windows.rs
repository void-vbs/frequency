//! The name of VB-CABLE's microphone, the one people pick in Discord or OBS.
//!
//! Windows shows it as "CABLE Output (VB-Audio Virtual Cable)": the endpoint and,
//! in brackets, its adapter. Discord puts the adapter first and larger, so
//! "Frequency" goes there and VB-Audio's name stays as that of the endpoint.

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
use windows::core::{GUID, HSTRING, PWSTR};

const OUR_NAME: &str = "Frequency";
/// From VB-CABLE's .inf file, for when the name it had is not known.
const ORIGINAL_NAME: &str = "CABLE Output";
const ADAPTER: &str = "VB-Audio Virtual Cable";
const HARDWARE_ID: &str = "VBAudioVACWDM";
/// Where Windows keeps `PKEY_DeviceInterface_FriendlyName` of an endpoint.
const STORED_ADAPTER: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc), pid: 6 };
/// Noted next to the original names when somebody asks for them back.
const KEEP_ORIGINAL: &str = "keep";

/// Makes the program do one of the tasks below and end, with no window.
const ARGUMENT: &str = "--microphone-name=";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Task {
    Rename,
    /// Like `Rename`, unless somebody asked for the original name before.
    Install,
    Restore,
    /// Like `Restore`, but leaves alone a name that Frequency did not set.
    Uninstall,
}

impl Task {
    const ALL: [(Self, &str); 4] = [
        (Self::Rename, "frequency"),
        (Self::Install, "install"),
        (Self::Restore, "original"),
        (Self::Uninstall, "uninstall"),
    ];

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
    /// Windows puts "2- " in front when a device was installed again.
    fn plain_adapter(&self) -> &str {
        match self.adapter.split_once("- ") {
            Some((number, rest)) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => rest,
            _ => &self.adapter,
        }
    }

    /// VB-Audio has more cables, with other adapter names.
    fn is_cable(&self) -> bool {
        let ours = |id: &String| id.eq_ignore_ascii_case(HARDWARE_ID);
        match self.plain_adapter() {
            ADAPTER => self.hardware_id.as_ref().is_none_or(ours),
            OUR_NAME => self.hardware_id.as_ref().is_some_and(ours),
            _ => false,
        }
    }

    fn is_renamed(&self) -> bool {
        self.adapter == OUR_NAME
    }

    /// As version 0.2 left it, with our name on the endpoint.
    fn is_renamed_before(&self) -> bool {
        !self.is_renamed() && self.description == OUR_NAME
    }
}

fn adapter_note(id: &str) -> String {
    format!("{id}#adapter")
}

/// What the tasks need from Windows.
trait Microphones {
    fn list(&self) -> Option<Vec<Endpoint>>;
    fn set_names(&mut self, id: &str, description: &str, adapter: &str) -> bool;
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
        Task::Install if windows.original(KEEP_ORIGINAL).is_some() => Ok(()),
        Task::Rename | Task::Install => {
            let endpoint = choose(&endpoints).ok_or(Problem::Missing)?;
            windows.forget(KEEP_ORIGINAL);
            if endpoint.is_renamed() {
                return Ok(());
            }
            let noted = windows.original(&endpoint.id).is_some();
            let description =
                if endpoint.is_renamed_before() { ORIGINAL_NAME } else { &endpoint.description };
            // First the notes, so that no change is left without its way back.
            if !(endpoint.is_renamed_before() && noted || windows.remember(&endpoint.id, description))
                || !windows.remember(&adapter_note(&endpoint.id), &endpoint.adapter)
            {
                return Err(Problem::Failed);
            }
            if !windows.set_names(&endpoint.id, ADAPTER, OUR_NAME) {
                windows.set_names(&endpoint.id, &endpoint.description, &endpoint.adapter);
                windows.forget(&adapter_note(&endpoint.id));
                if !endpoint.is_renamed_before() {
                    windows.forget(&endpoint.id);
                }
                return Err(Problem::Failed);
            }
            Ok(())
        }
        Task::Restore => {
            let endpoint = choose(&endpoints).ok_or(Problem::Missing)?;
            restore(endpoint, windows)?;
            // Not worth failing for: the next installation would only rename it again.
            windows.remember(KEEP_ORIGINAL, "1");
            Ok(())
        }
        Task::Uninstall => {
            let mut result = Ok(());
            for endpoint in endpoints.iter().filter(|e| e.is_cable()) {
                if windows.original(&endpoint.id).is_some() {
                    result = restore(endpoint, windows).and(result);
                }
            }
            windows.forget_all();
            result
        }
    }
}

fn restore(endpoint: &Endpoint, windows: &mut impl Microphones) -> Result<(), Problem> {
    let (id, note) = (&endpoint.id, adapter_note(&endpoint.id));
    let renamed = endpoint.is_renamed();
    // Somebody may have given it another name since then, which stays.
    let ours = if renamed { endpoint.description == ADAPTER } else { endpoint.description == OUR_NAME };
    if renamed || ours {
        let description = match windows.original(id) {
            _ if !ours => endpoint.description.clone(),
            Some(name) => name,
            None => ORIGINAL_NAME.into(),
        };
        let adapter = if renamed {
            windows.original(&note).unwrap_or_else(|| ADAPTER.into())
        } else {
            endpoint.adapter.clone()
        };
        if !windows.set_names(id, &description, &adapter) {
            return Err(Problem::Failed);
        }
    }
    windows.forget(id);
    windows.forget(&note);
    Ok(())
}

/// Runs a task, which needs administrator rights, and returns the exit code.
pub fn run(task: Task) -> u32 {
    let (tell, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut result = perform(task, &mut Windows);
        // Right after installing the driver, Windows takes a moment to add it.
        for _ in 0..5 {
            if !matches!(task, Task::Rename | Task::Install) || result != Err(Problem::Missing) {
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
    Some(CableMic { name: endpoint.full_name.clone(), renamed: endpoint.is_renamed() })
}

struct Windows;

impl Microphones for Windows {
    fn list(&self) -> Option<Vec<Endpoint>> {
        let _com = Com::start();
        list().ok()
    }

    fn set_names(&mut self, id: &str, description: &str, adapter: &str) -> bool {
        let _com = Com::start();
        set_names(id, description, adapter).is_ok()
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
fn set_names(id: &str, description: &str, adapter: &str) -> windows::core::Result<()> {
    // SAFETY: the callers have started COM on this thread.
    unsafe {
        let device = enumerator()?.GetDevice(&HSTRING::from(id))?;
        let store = device.OpenPropertyStore(STGM_READWRITE)?;
        write(&store, &STORED_ADAPTER, adapter)?;
        write(&store, &PKEY_Device_DeviceDesc, description)?;
        store.Commit()?;
        drop(store);
        // Trust what can be read back, not the lack of an error.
        let store = device.OpenPropertyStore(STGM_READ)?;
        let is = |key, name| read(&store, key).as_deref() == Some(name);
        if is(&PKEY_Device_DeviceDesc, description) && is(&PKEY_DeviceInterface_FriendlyName, adapter) {
            Ok(())
        } else {
            Err(E_FAIL.into())
        }
    }
}

fn write(store: &IPropertyStore, key: &PROPERTYKEY, text: &str) -> windows::core::Result<()> {
    let text = HSTRING::from(text);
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
    // SAFETY: `value` points to `text`, which outlives the call.
    unsafe { store.SetValue(key, &*value) }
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
        fn set_names(&mut self, id: &str, description: &str, adapter: &str) -> bool {
            if !self.read_only {
                let endpoint = self.endpoints.iter_mut().find(|e| e.id == id).unwrap();
                (endpoint.description, endpoint.adapter) = (description.into(), adapter.into());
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

    fn names(fake: &Fake) -> Vec<String> {
        fake.endpoints.iter().map(|e| format!("{} ({})", e.description, e.adapter)).collect()
    }

    const OURS: &str = "VB-Audio Virtual Cable (Frequency)";
    const THEIRS: &str = "CABLE Output (VB-Audio Virtual Cable)";

    #[test]
    fn only_vb_cable_is_recognised() {
        for good in [
            cable("a"),
            endpoint("a", "CABLE Output", ADAPTER, None),
            endpoint("a", "Whatever", "2- VB-Audio Virtual Cable", Some("vbaudiovacwdm")),
            endpoint("a", ADAPTER, OUR_NAME, Some(HARDWARE_ID)),
        ] {
            assert!(good.is_cable(), "{good:?}");
        }
        for bad in [
            endpoint("a", ADAPTER, OUR_NAME, None),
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
                endpoint("cable", "Mi micrófono", "2- VB-Audio Virtual Cable", Some(HARDWARE_ID)),
            ],
            ..Fake::default()
        };
        // Twice: the second one must not take our names for the original ones.
        for _ in 0..2 {
            assert_eq!(perform(Task::Install, &mut fake), Ok(()));
            assert_eq!(names(&fake), ["Micrófono (WO Mic Device)", OURS]);
        }
        assert_eq!(perform(Task::Restore, &mut fake), Ok(()));
        let restored = ["Micrófono (WO Mic Device)", "Mi micrófono (2- VB-Audio Virtual Cable)"];
        assert_eq!(names(&fake), restored);
        // Whoever asked for the original keeps it after updating.
        assert_eq!(perform(Task::Install, &mut fake), Ok(()));
        assert_eq!(names(&fake), restored);
        assert_eq!(perform(Task::Rename, &mut fake), Ok(()));
        assert_eq!(perform(Task::Install, &mut fake), Ok(()));
        assert_eq!(names(&fake)[1], OURS);
    }

    #[test]
    fn updates_the_name_of_version_0_2() {
        for noted in [true, false] {
            let mut fake = Fake { endpoints: vec![cable("cable")], ..Fake::default() };
            fake.endpoints[0].description = OUR_NAME.into();
            if noted {
                fake.remember("cable", "Podcast");
            }
            assert_eq!(perform(Task::Install, &mut fake), Ok(()));
            assert_eq!(names(&fake), [OURS]);
            assert_eq!(perform(Task::Uninstall, &mut fake), Ok(()));
            let original = if noted { "Podcast (VB-Audio Virtual Cable)" } else { THEIRS };
            assert_eq!(names(&fake), [original]);
        }
    }

    #[test]
    fn respects_names_it_did_not_set() {
        let mut fake = Fake { endpoints: vec![cable("cable")], ..Fake::default() };
        fake.endpoints[0].description = OUR_NAME.into();
        assert_eq!(perform(Task::Uninstall, &mut fake), Ok(()));
        assert_eq!(names(&fake), ["Frequency (VB-Audio Virtual Cable)"], "typed by hand, so it stays");
        assert_eq!(perform(Task::Restore, &mut fake), Ok(()));
        assert_eq!(names(&fake), [THEIRS], "asked for with the button");

        perform(Task::Rename, &mut fake).unwrap();
        fake.endpoints[0].description = "Podcast".into();
        assert_eq!(perform(Task::Restore, &mut fake), Ok(()));
        assert_eq!(names(&fake), ["Podcast (VB-Audio Virtual Cable)"]);
    }

    #[test]
    fn uninstalling_restores_even_a_device_that_is_gone() {
        let mut fake = Fake { endpoints: vec![cable("cable")], ..Fake::default() };
        perform(Task::Rename, &mut fake).unwrap();
        fake.endpoints[0].state = DEVICE_STATE_NOTPRESENT;
        assert_eq!(perform(Task::Uninstall, &mut fake), Ok(()));
        assert_eq!(names(&fake), [THEIRS]);
        assert!(fake.originals.is_empty());
        assert_eq!(perform(Task::Uninstall, &mut Fake::default()), Ok(()));
    }

    #[test]
    fn problems_leave_everything_as_it_was() {
        for task in [Task::Rename, Task::Install, Task::Restore] {
            assert_eq!(perform(task, &mut Fake::default()), Err(Problem::Missing));
            assert_eq!(perform(task, &mut Fake { broken: true, ..Fake::default() }), Err(Problem::Failed));
        }
        let mut fake = Fake { endpoints: vec![cable("cable")], read_only: true, ..Fake::default() };
        assert_eq!(perform(Task::Rename, &mut fake), Err(Problem::Failed));
        assert_eq!(names(&fake), [THEIRS]);
        assert!(fake.originals.is_empty());
    }

    #[test]
    fn the_installer_uses_the_same_arguments() {
        let hooks = include_str!("../../installer/hooks.nsh");
        for (task, _) in Task::ALL {
            let argument = task.argument();
            assert_eq!(Task::from_arguments(["x".into(), argument.clone()].into_iter()), Some(task));
            // The buttons in Settings ask for the other two.
            assert_eq!(
                hooks.contains(&argument),
                matches!(task, Task::Install | Task::Uninstall),
                "{argument}"
            );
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
