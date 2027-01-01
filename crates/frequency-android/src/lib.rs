//! Functions of `NativeBridge.kt`. Senders live in a table and Kotlin only holds
//! a number, so a late or repeated call can never touch freed memory.

use frequency_core::FRAME;
use frequency_core::crypto::Identity;
use frequency_core::pairing::{PairingUri, decode_key, encode_key};
use frequency_core::sender::{End, KnownPc, Sender, SenderConfig, SenderEvent, Target, parse_address};
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JByteBuffer, JClass, JString};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{Env, EnvUnowned};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

type Result<T> = std::result::Result<T, jni::errors::Error>;

#[derive(Default)]
struct Table {
    last: jlong,
    senders: HashMap<jlong, Arc<Sender>>,
}

static TABLE: LazyLock<Mutex<Table>> = LazyLock::new(Mutex::default);

fn table() -> MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}

fn sender(handle: jlong) -> Option<Arc<Sender>> {
    table().senders.get(&handle).cloned()
}

fn optional(env: &Env, text: &JString) -> Result<Option<String>> {
    if text.is_null() { Ok(None) } else { text.try_to_string(env).map(Some) }
}

/// Private and public key. Kotlin encrypts them before storing them.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_newIdentity<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
) -> JByteArray<'a> {
    env.with_env(|env| -> Result<_> {
        match Identity::generate() {
            Ok(identity) => env.byte_array_from_slice(&identity.to_bytes()[..]),
            Err(_) => Ok(JByteArray::null()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Name of the PC in a pairing code, or null when it is not one.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_codeName<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    text: JString<'a>,
) -> JString<'a> {
    env.with_env(|env| -> Result<_> {
        match PairingUri::parse(&text.try_to_string(env)?) {
            Some(code) => JString::from_str(env, code.name),
            None => Ok(JString::null()),
        }
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Starts pairing when `code` is given, or connecting to `key` otherwise.
/// Returns 0 when the arguments are not valid.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)] // The JVM decides the shape.
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_start<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    identity: JByteArray<'a>,
    name: JString<'a>,
    muted: jboolean,
    code: JString<'a>,
    key: JString<'a>,
    address: JString<'a>,
) -> jlong {
    env.with_env(|env| -> Result<_> {
        let bytes = env.convert_byte_array(&identity)?;
        let code = optional(env, &code)?;
        let key = optional(env, &key)?;
        let address = optional(env, &address)?;
        let target = match code {
            Some(code) => PairingUri::parse(&code).map(Target::Pair),
            None => key.as_deref().and_then(decode_key).map(|key| {
                Target::Known(KnownPc { key, address: address.as_deref().and_then(parse_address) })
            }),
        };
        let (Some(identity), Some(target)) = (Identity::from_bytes(&bytes), target) else { return Ok(0) };
        let name = name.try_to_string(env)?;
        let Ok(sender) = Sender::start(SenderConfig { identity, name, target, muted }) else { return Ok(0) };
        let mut table = table();
        table.last += 1;
        let handle = table.last;
        table.senders.insert(handle, Arc::new(sender));
        Ok(handle)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Sends 10 ms from a direct buffer and returns its peak in dBFS.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_pushFrame<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
    buffer: JByteBuffer<'a>,
) -> jfloat {
    env.with_env(|env| -> Result<_> {
        let Some(sender) = sender(handle) else { return Ok(-100.0) };
        if env.get_direct_buffer_capacity(&buffer)? < FRAME * 2 {
            return Ok(-100.0);
        }
        let bytes = env.get_direct_buffer_address(&buffer)?.cast::<[u8; FRAME * 2]>();
        // SAFETY: the buffer is alive for this call, large enough as checked
        // above, and only the calling thread uses it. Bytes need no alignment.
        let bytes = unsafe { bytes.read_unaligned() };
        let samples = std::array::from_fn(|i| i16::from_ne_bytes([bytes[i * 2], bytes[i * 2 + 1]]));
        Ok(sender.push_frame(&samples))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// Waits for an event and returns it as JSON, or null when none came.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_nextEvent<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
    timeout_ms: jint,
) -> JString<'a> {
    env.with_env(|env| -> Result<_> {
        let timeout = Duration::from_millis(u64::try_from(timeout_ms).unwrap_or(0));
        let Some(event) = sender(handle).and_then(|s| s.next_event(timeout)) else {
            return Ok(JString::null());
        };
        let json = match event {
            SenderEvent::Connecting => json!({"type": "connecting"}),
            SenderEvent::Connected { id, key, name, address } => json!({
                "type": "connected",
                "id": id,
                "key": encode_key(&key),
                "name": name,
                "address": address.to_string(),
            }),
            SenderEvent::Reconnecting => json!({"type": "reconnecting"}),
            SenderEvent::Muted(muted) => json!({"type": "muted", "muted": muted}),
            SenderEvent::Ended(end) => json!({"type": "ended", "reason": match end {
                End::ByPc => "by_pc",
                End::Forgotten => "forgotten",
                End::PairingExpired => "pairing_expired",
                End::PairingFailed => "pairing_failed",
                End::Internal => "internal",
            }}),
        };
        JString::from_str(env, json.to_string())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_setMuted<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
    muted: jboolean,
) {
    if let Some(sender) = sender(handle) {
        sender.set_muted(muted);
    }
}

/// `percent` is -1 when unknown.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_setBattery<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
    percent: jint,
) {
    if let Some(sender) = sender(handle) {
        sender.set_battery(u8::try_from(percent).ok().filter(|p| *p <= 100));
    }
}

/// `dbm` is the lowest number when unknown.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_setSignal<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
    dbm: jint,
) {
    if let Some(sender) = sender(handle) {
        sender.set_signal(Some(dbm).filter(|dbm| *dbm != jint::MIN));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_networkChanged<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
) {
    if let Some(sender) = sender(handle) {
        sender.network_changed();
    }
}

/// Last round trip in milliseconds, or -1.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_rttMs<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
) -> jint {
    sender(handle).and_then(|s| s.rtt_ms()).map_or(-1, |rtt| rtt.min(9999) as jint)
}

/// Percentage of the last seconds of audio that the PC had to make up, or -1.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_lossPct<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
) -> jfloat {
    sender(handle).and_then(|s| s.loss_pct()).unwrap_or(-1.0)
}

/// Says goodbye to the PC and frees the sender.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_frequencymic_engine_NativeBridge_stop<'a>(
    _: EnvUnowned<'a>,
    _: JClass<'a>,
    handle: jlong,
) {
    let removed = table().senders.remove(&handle);
    // Outside the table's lock, since dropping waits for a thread. Another
    // thread may still be using it for a moment, so say goodbye right now.
    if let Some(sender) = removed {
        sender.stop();
    }
}
