//! Direct calls to Windows.

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, GetLastError, LocalFree, SYSTEMTIME, WAIT_OBJECT_0,
};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_ANY, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    AvSetMmThreadCharacteristicsW, GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

type CryptCall =
    unsafe extern "system" fn(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> windows_sys::core::BOOL;

unsafe extern "system" fn seal(
    input: *const CRYPT_INTEGER_BLOB,
    output: *mut CRYPT_INTEGER_BLOB,
) -> windows_sys::core::BOOL {
    // SAFETY: the caller passes valid blobs; every other argument is optional.
    unsafe { CryptProtectData(input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, output) }
}

unsafe extern "system" fn unseal(
    input: *const CRYPT_INTEGER_BLOB,
    output: *mut CRYPT_INTEGER_BLOB,
) -> windows_sys::core::BOOL {
    // SAFETY: as above.
    unsafe {
        CryptUnprotectData(input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, output)
    }
}

fn crypt(call: CryptCall, bytes: &[u8]) -> Option<Vec<u8>> {
    let input =
        CRYPT_INTEGER_BLOB { cbData: bytes.len().try_into().ok()?, pbData: bytes.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: `input` describes `bytes`, which outlives the call and is only
    // read. On success Windows fills `output`, which we copy and then free.
    unsafe {
        if call(&input, &mut output) == 0 || output.pbData.is_null() {
            return None;
        }
        let copy = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(copy)
    }
}

/// Encrypts with the Windows account (DPAPI).
pub fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    crypt(seal, bytes)
}

pub fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    crypt(unseal, bytes)
}

/// Audio priority for the current thread.
pub fn prioritize_thread() {
    let mut task = 0;
    // SAFETY: a null-terminated name and a valid pointer.
    unsafe { AvSetMmThreadCharacteristicsW(wide("Pro Audio").as_ptr(), &mut task) };
}

/// Windows slows down hidden windows and their timers, which would be heard.
pub fn forbid_throttling() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: the pointer and size describe `state`. Failure is harmless.
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        );
    }
}

pub fn windows_is_in_spanish() -> bool {
    // SAFETY: no arguments. The low 10 bits are the language; 0x0a is Spanish.
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x0a }
}

/// Such as `2026-12-26 18.05.09`, valid in a file name.
pub fn local_time() -> String {
    // SAFETY: plain numbers, for which zero is valid, filled by Windows.
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Opens a folder or web address with its usual program.
pub fn open(target: &str) -> bool {
    let (verb, target) = (wide("open"), wide(target));
    // SAFETY: null-terminated strings that outlive the call.
    let result =
        unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    // Values up to 32 are errors.
    result as usize > 32
}

pub enum Elevated {
    Finished,
    /// The person said no to the administrator prompt.
    Declined,
    Failed,
}

/// Runs a program as administrator and waits for it to end.
pub fn run_elevated(program: &str, arguments: &str, folder: &str, wait_ms: u32) -> Elevated {
    let (verb, program, arguments, folder) = (wide("runas"), wide(program), wide(arguments), wide(folder));
    // SAFETY: every pointer is a null-terminated string that outlives the call,
    // and the process handle is closed once.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = program.as_ptr();
        info.lpParameters = arguments.as_ptr();
        info.lpDirectory = folder.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            return if GetLastError() == ERROR_CANCELLED { Elevated::Declined } else { Elevated::Failed };
        }
        if info.hProcess.is_null() {
            return Elevated::Failed;
        }
        let ended = WaitForSingleObject(info.hProcess, wait_ms) == WAIT_OBJECT_0;
        CloseHandle(info.hProcess);
        if ended { Elevated::Finished } else { Elevated::Failed }
    }
}

/// The VB-CABLE driver is registered, even if its device needs a restart.
pub fn cable_driver_registered() -> bool {
    let key = wide(r"SYSTEM\CurrentControlSet\Services\VBAudioVACMME");
    let value = wide("ImagePath");
    // SAFETY: null-terminated strings; no output is requested.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            null_mut(),
            null_mut(),
        ) == 0
    }
}
