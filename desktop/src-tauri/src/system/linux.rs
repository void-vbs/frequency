//! What Linux offers outside of sound: permissions, the tray, the firewall.

use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// As is. Not every desktop has a keyring, so what protects the key is that the
/// file can only be read by its owner, which `settings` sees to.
pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    Some(bytes.to_vec())
}

pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    Some(bytes.to_vec())
}

/// Audio priority for the current thread, granted by RealtimeKit if it is there.
pub fn prioritize_thread() {
    // SAFETY: no arguments and it cannot fail.
    let thread = unsafe { libc::gettid() };
    // Elsewhere, since the sound should not wait for the answer.
    let _ = std::thread::Builder::new().name("frequency-rtkit".into()).spawn(move || {
        const NAME: &str = "org.freedesktop.RealtimeKit1";
        let Ok(bus) = zbus::blocking::Connection::system() else { return };
        // The same as sound servers ask for. Real time would be for shorter tasks.
        let arguments = (thread as u64, -11_i32);
        let _ = bus.call_method(
            Some(NAME),
            "/org/freedesktop/RealtimeKit1",
            Some(NAME),
            "MakeThreadHighPriority",
            &arguments,
        );
    });
}

/// Before anything else, while there is a single thread.
pub fn prepare() {
    // With NVIDIA's own driver, WebKit's fast path leaves the window empty.
    if Path::new("/proc/driver/nvidia/version").exists()
        && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
    {
        // SAFETY: called at the start of `main`, before any other thread.
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }
}

pub fn is_in_spanish() -> bool {
    // In the order the C library looks at them.
    let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
    ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set).is_some_and(|lang| lang.starts_with("es"))
}

pub fn computer_name() -> String {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let name = name.trim();
    if name.is_empty() { "PC".into() } else { name.into() }
}

/// Such as `2026-12-26 18.05.09`, valid in a file name.
pub fn local_time() -> String {
    // SAFETY: plain numbers, for which zero is valid, filled by the C library.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}.{:02}.{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}

/// A program of the system. An AppImage points these variables at its own copies
/// of the libraries, which other programs must not load.
fn program(name: &str) -> Command {
    let mut command = Command::new(name);
    if let Some(image) = std::env::var_os("APPDIR") {
        let image = image.to_string_lossy().into_owned();
        for (name, value) in std::env::vars_os() {
            let text = value.to_string_lossy();
            if !image.is_empty() && name != "APPDIR" && text.contains(&image) {
                let rest: Vec<&str> = text.split(':').filter(|part| !part.contains(&image)).collect();
                if rest.iter().all(|part| part.is_empty()) {
                    command.env_remove(name);
                } else {
                    command.env(name, rest.join(":"));
                }
            }
        }
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// Opens a folder or web address with its usual program.
pub fn open(target: &str) -> bool {
    let Ok(mut child) = program("xdg-open").arg(target).spawn() else { return false };
    // It may stay as long as the browser does, so only an early end says something.
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Ok(Some(status)) = child.try_wait() {
            return status.success();
        }
    }
    std::thread::spawn(move || child.wait());
    true
}

// --- The window ---

/// This desktop places windows side by side, and would do so with ours.
pub fn tiles_windows() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    is_tiling(&desktop, |variable| std::env::var_os(variable).is_some_and(|value| !value.is_empty()))
}

fn is_tiling(desktop: &str, is_set: impl Fn(&str) -> bool) -> bool {
    const DESKTOPS: [&str; 13] = [
        "awesome",
        "bspwm",
        "dwl",
        "dwm",
        "herbstluftwm",
        "hyprland",
        "i3",
        "leftwm",
        "niri",
        "qtile",
        "river",
        "sway",
        "xmonad",
    ];
    // Started by hand, they may not say their name.
    const VARIABLES: [&str; 5] =
        ["HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK", "I3SOCK", "NIRI_SOCKET", "BSPWM_SOCKET"];
    desktop.split(':').any(|name| DESKTOPS.contains(&name.to_ascii_lowercase().as_str()))
        || VARIABLES.into_iter().any(is_set)
}

// --- The tray ---

/// Without this library the tray cannot even be tried: it would end the program.
pub fn has_tray_library() -> bool {
    ["libayatana-appindicator3.so.1", "libappindicator3.so.1"].into_iter().any(|name| {
        let Ok(name) = CString::new(name) else { return false };
        // SAFETY: a null-terminated string. It stays loaded for who uses it next.
        unsafe { !libc::dlopen(CStr::as_ptr(&name), libc::RTLD_LAZY).is_null() }
    })
}

/// Somebody is showing tray icons now. Plain GNOME, for one, does not.
pub fn has_tray() -> bool {
    has_tray_library() && has_owner(zbus::blocking::Connection::session(), "org.kde.StatusNotifierWatcher")
}

/// A program with this name is running on the bus.
fn has_owner(bus: zbus::Result<zbus::blocking::Connection>, name: &str) -> bool {
    const BUS: &str = "org.freedesktop.DBus";
    bus.and_then(|bus| bus.call_method(Some(BUS), "/org/freedesktop/DBus", Some(BUS), "NameHasOwner", &name))
        .and_then(|answer| answer.body().deserialize::<bool>())
        .unwrap_or(false)
}

// --- The firewall ---

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Firewall {
    Ufw,
    Firewalld,
}

/// Fixed texts that run as administrator. Nothing from outside ever goes in, and
/// they let in only the private networks, only on Frequency's port.
const OPEN_UFW: &str = "\
for net in 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10; do
  ufw allow proto udp from $net to any port 47800 comment Frequency || exit 1
done";
const OPEN_FIREWALLD: &str = "\
for net in 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10; do
  rule=\"rule family=ipv4 source address=$net port port=47800 protocol=udp accept\"
  firewall-cmd --permanent --add-rich-rule=\"$rule\" || exit 1
  firewall-cmd --add-rich-rule=\"$rule\" || exit 1
done";

impl Firewall {
    /// The one that is on and may be keeping phones out.
    pub fn active() -> Option<Self> {
        let ufw = std::fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
        if ufw.lines().any(|line| line.trim().eq_ignore_ascii_case("ENABLED=yes")) {
            return Some(Self::Ufw);
        }
        // Fedora's desktops already let in ports like ours. Asking firewalld itself
        // can bring up a password prompt, so this only looks at what is there.
        let open = Path::new("/usr/lib/firewalld/zones/FedoraWorkstation.xml").exists();
        let running = || has_owner(zbus::blocking::Connection::system(), "org.fedoraproject.FirewallD1");
        (!open && running()).then_some(Self::Firewalld)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ufw => "ufw",
            Self::Firewalld => "firewalld",
        }
    }

    /// Lets phones of the local network in. The system asks for the password.
    pub fn open(self) -> Elevated {
        let script = match self {
            Self::Ufw => OPEN_UFW,
            Self::Firewalld => OPEN_FIREWALLD,
        };
        match program("pkexec").args(["/bin/sh", "-c", script]).status().map(|s| s.code()) {
            Ok(Some(0)) => Elevated::Done,
            Ok(Some(126)) => Elevated::Declined,
            _ => Elevated::Failed,
        }
    }
}

pub enum Elevated {
    Done,
    /// The person closed the password prompt.
    Declined,
    Failed,
}

/// Creates the folder for the app's data, closed to other people.
pub fn create_private_folder(folder: &PathBuf) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

/// Writes a new file that only its owner can read.
pub fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // One left by a power cut could have other permissions.
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_of_the_rules_is_ours() {
        let port = frequency_core::DEFAULT_PORT.to_string();
        assert!(OPEN_UFW.contains(&port) && OPEN_FIREWALLD.contains(&port));
    }

    #[test]
    fn tiling_desktops_are_recognised() {
        for desktop in ["Hyprland", "sway", "sway:wlroots", "i3", "niri", "river", "bspwm"] {
            assert!(is_tiling(desktop, |_| false), "{desktop}");
        }
        for desktop in ["", "GNOME", "ubuntu:GNOME", "KDE", "XFCE", "X-Cinnamon", "labwc:wlroots"] {
            assert!(!is_tiling(desktop, |_| false), "{desktop}");
        }
        assert!(is_tiling("", |variable| variable == "I3SOCK"));
    }

    #[test]
    fn local_time_fits_in_a_file_name() {
        let time = local_time();
        assert_eq!(time.len(), 19, "{time}");
        assert!(time.chars().all(|c| c.is_ascii_digit() || "- .".contains(c)), "{time}");
    }

    #[test]
    fn private_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("frequency-private-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        create_private_folder(&folder).unwrap();
        let file = folder.join("x");
        std::fs::write(&file, "old").unwrap();
        write_private_file(&file, b"new").unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&folder), mode(&file)), (0o700, 0o600));
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
