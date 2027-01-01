# Frequency: architecture and contracts

Frequency turns an Android phone into a Windows or Linux microphone over the local Wi-Fi.
No ads, accounts, internet servers or telemetry. Priorities, in order:
audio quality, privacy, ease of use, looks.

This file is the contract between the parts. If a part needs a change here,
change this file first, then the code.

## Layout

| Path | What it is |
|---|---|
| `crates/frequency-core` | Protocol, crypto, audio processing, receiver and sender. Plain Rust, no UI |
| `crates/frequency-android` | `cdylib` with the JNI bridge over the core's sender |
| `desktop/src-tauri` | Windows and Linux app (Tauri 2): audio output, tray, commands, installers. What depends on the system is in `src/sound`, `src/cable` and `src/system`, one file for each |
| `desktop/ui` | Its interface: static HTML, CSS and JS modules, no build step, no CDN |
| `android/` | Android app: Kotlin, Jetpack Compose, minSdk 26, targetSdk 36 |
| `design/` | Brand guide, tokens, logo and icon sources |

App id: `io.github.frequencymic` (Tauri identifier and Android package).

## Audio path

1. Android `AudioRecord`, 48 kHz, mono, 16-bit, 10 ms frames (480 samples), in a
   microphone foreground service.
2. Opus at 128 kbit/s, low delay (2.5 ms), encrypted. Uncompressed PCM with a PC
   from before 0.5. See "The network".
3. PC: jitter buffer (reorder, drop duplicates, conceal losses), clock-drift
   correction by fine resampling, optional noise suppression and studio
   sound (see "Noise and studio sound"), optional
   voice changer, gain, limiter at -1 dBFS. With gain at 0, suppression and voice
   changer off and equal clocks, what comes out is bit for bit what was decoded, below the limiter's ceiling.
4. WASAPI shared output (`cpal`) to the chosen device, by default the one whose
   name contains `CABLE Input`. Other programs record from
   `CABLE Output`, which can be shown as `Frequency` (see "Microphone name").

Never play to the speakers by default: with no cable found, the state is
`no_cable` and nothing is played until the user picks a device.

Buffer targets: `low` 20 ms, `balanced` 40 ms, `stable` 100 ms. A bad network
raises them on its own, up to 80, 150 and 300 ms, and they come back slowly. The
audio callback must not lock, allocate or do IO. Speed correction never exceeds
0.3 %; larger differences are fixed by a jump with a 5 ms crossfade.

The device is open only while a phone is connected (and 10 s more), because an
open device keeps Windows from sleeping.

### The network

Measured on a real one: no packet was lost, but about once a second nothing came
from the phone for 30 to 100 ms, and then everything at once, as if its radio had
left the channel. Wi-Fi also loses short bursts, and sometimes somebody else takes
the channel for seconds. `stream.rs` holds the sending side and has no sockets or clocks, so
`tests/network.rs` runs all of this in simulated time.

- **Less traffic.** Each packet carries its frame and the three before it, so a
  burst of three is repaired with no packet of its own. That is 105 packets and
  0.57 Mbit/s with every header, against 202 and 1.64 up to 0.4.
- **Nothing old waits.** Sending never blocks, and the system's send buffer is
  small. What does not fit goes inside a later packet, up to 80 ms old.
- **Holding back.** The phone pings every 200 ms. If two answers
  in a row take over 50 ms, packets are waiting in a queue somewhere, perhaps
  one that no program can see: the phone sends one
  packet of eight frames every 40 ms, each frame twice, and goes back after 5
  calm seconds, or more if that turned out to be too soon. With 300 ms waiting,
  or no answer in 1.5 s, it sends only pings until the queue is empty.
- **Learning the stalls.** The buffer covers the second worst lateness of the
  last 30 s, up to the limits above. It grows inside the gap that taught it,
  without skipping anything, and shrinks 2 ms per second once the network is calm.
- **Priority.** Both sides mark their packets as voice (DSCP EF). Linux and
  Android turn it into a better Wi-Fi queue. Windows ignores it.
- **Codec.** `unsafe-libopus` is libopus 1.3.1 translated to Rust by a tool, so
  it builds everywhere with cargo alone. It is as `unsafe` as C: `codec.rs` only
  gives it frames of one size and kind, and only from paired phones. The size is
  constant because a variable one would tell something about what is said.
- **Status.** Advice about going closer to the router is shown only if the phone
  says that its signal is under -72 dBm.

| Simulated, in balanced mode | 0.4 | now |
|---|---|---|
| Stalls, 2 min: gaps | 53 | 9, seven of them in the first 15 s |
| Stalls and 3 % lost, 2 min: gaps | 56 | 9 |
| 3 s of congestion: audio lost in that minute | 8.0 % | 0.8 % |
| 20 s of congestion: audio lost in that minute | 55 % | 2.2 % |
| The same: worst round trip | 12.5 s | 0.2 s |

Time in the buffer with stalls goes from about 78 to 102 ms. That is the price.

Version 0.4 over real sockets in a network limited to 1 Mbit/s for 12 s (`tc netem`
in its own network namespace) lost half of the audio and showed round trips of
9999 ms without ever disconnecting: its queue grew slowly, so answers kept coming,
each older than the last. This version does not notice that limit.

### Noise and studio sound

- `audio/deep.rs`: DeepFilterNet3 (`deep_filter`, cargo feature `deep`, only on
  the PC). It adds 30 ms. Its limits are those of its own command line, -15, 35
  and 35 dB; the library's defaults damage speech with typing on top.
- It loads on its own thread. RNNoise (`nnnoiseless`, 12 ms) works meanwhile, and
  takes over if the network uses more than half of a core.
- `audio/polish.rs`: high-pass at 75 Hz, a leveller towards -20 dBFS that only
  learns from speech, a soft 3:1 compressor and a light equaliser. No delay.
  After a pause of 400 ms everything is 15 dB lower until a sound holds for 30 ms.
  Otherwise, what lifts a quiet voice lifts a knock or a click just as much.

### Voice changer

`crates/frequency-core/src/audio/voice`. It runs on the audio thread, never in
the device's callback, and everything it needs is allocated at the start.

- Pitch and formants: TD-PSOLA. A tracker (normalised correlation at 12 kHz,
  60 to 600 Hz) finds the vocal cords' vibrations, each one becomes a grain, and
  grains are laid closer or further apart (pitch) and read faster or slower
  (formants). Breath and consonants keep their timing. It adds 25 ms.
- Effects without a pitch change (radio, telephone, cave) add no delay.
- `natural` is off: the samples are not touched.
- A change of voice runs the old and the new one together until the new one is
  ready, then fades in 20 ms. Turning a control only moves a parameter.
- `feminine` and `anime` aim at a pitch, so they work from a low or a high voice.
  They learn the speaker's usual pitch in the first second of speech.

`cargo run --release --example render-voices -- in.wav folder` renders a 48 kHz
recording with every voice and prints level and cost.

## Protocol v1 (UDP, default port 47800)

All traffic uses one UDP port. Integers are little endian.
Header: `type u8`, `version u8 = 1`.

| Type | Name | Rest of the packet |
|---|---|---|
| 0x01 | PAIR_INIT | Noise message 1 |
| 0x02 | PAIR_RESP | Noise message 2 |
| 0x03 | HELLO_INIT | Noise message 1 |
| 0x04 | HELLO_RESP | Noise message 2 |
| 0x10 | DATA | `session u32`, `nonce u64`, ciphertext |

- Crypto is the `snow` crate only; nothing hand-made.
  Pairing: `Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s`. Reconnecting:
  `Noise_IK_25519_ChaChaPoly_BLAKE2s`. The phone initiates; the PC's static
  public key comes from the QR code. The prologue is `frequency/1`.
- The payload of message 1 is JSON `{name, session, opus}`: the phone's name, the
  session id it uses to receive and whether it understands `OPUS`, false when
  missing. The payload of message 2 is the same for the PC. Unknown fields are
  ignored, here and in every other JSON.
- DATA uses stateless transport with explicit nonces and a 1024-wide replay
  window per direction.
- A pairing token is 32 random bytes, valid for 120 s and one use. With IKpsk2
  the phone proves it knows the token only with its first valid DATA packet, so
  the PC stores the phone and replaces any active session only then. The same
  rule stops a replayed HELLO_INIT from cutting a live session.
- HELLO_INIT from an unknown static key is ignored silently. Handshakes are
  rate-limited per address. Malformed packets never panic.
- The phone sends HELLO_INIT to the last address and to the LAN broadcast
  address, with retries and backoff. Only the paired PC can answer, so this is
  also the discovery.
- A PAIR_INIT that arrives with no code open is answered with a random token. The
  phone cannot read the answer, which tells it that its code expired and not that
  the PC is missing.
- DATA plaintext: `kind u8`, then the body.
  - `0x01 AUDIO`: `seq u32`, `flags u8` (bit 0: muted), 480 x `i16`. While muted
    the phone sends no audio, only PING.
    `seq` keeps counting while muted, at the pace of the microphone. The first
    three frames of a mute are sent with the flag set, the first one fading out.
  - `0x02 PING` (phone, every 200 ms): JSON
    `{t, muted, battery, rtt, signal}`. `battery` (percent), `rtt` (usual round trip,
    ms) and `signal` (the phone's Wi-Fi, dBm) may be null or missing.
  - `0x03 PONG` (PC): JSON `{t, mute_request, level_db, loss}`. `loss` is the
    percentage of the last 5 s that had to be made up, and may be missing. `mute_request` is null
    unless the PC asked for a mute state the phone has not confirmed yet.
  - `0x04 CONTROL` (PC): JSON `{muted: bool}`
  - `0x05 BYE`: `reason u8`: 0 ended by the user, 1 the program is closing (the
    phone keeps trying), 2 replaced by another phone, 3 pairing deleted
  - `0x06 OPUS`: `seq u32`, then 1 to 8 frames, oldest first, each `age u8` (bit 7:
    muted; the rest: how many frames before `seq`) and 160 bytes. Only sent to a PC
    that said `opus`.
- 5 s without valid packets means the connection is lost; the phone reconnects
  on its own until the user stops it.

QR content, also usable as a deep link (the app must then ask the user to
confirm before pairing):
`frequency://pair?v=1&k=<PC public key>&t=<token>&h=<ip,ip>&p=<port>&n=<PC name>`
with `k` and `t` in base64url without padding and `n` percent-encoded.

Secrets: the PC keeps its private key and paired phones in its app data folder,
the key protected with DPAPI on Windows. On Linux, where not every desktop has a
keyring, the folder is 0700 and its files 0600. Packets from outside the private
IPv4 ranges are dropped before anything else. Android encrypts its key with an Android Keystore
key and excludes it from backups. Never log keys, tokens or audio.

## Desktop: Rust to UI

`window.__TAURI__` is on (`withGlobalTauri`). Commands (camelCase in JS args):

| Command | Returns |
|---|---|
| `get_state` | `AppState` |
| `update_settings {patch}` | `AppState` |
| `start_pairing` | `{qr_svg, uri, expires_in}` |
| `cancel_pairing` | nothing |
| `set_muted {muted}` | nothing |
| `disconnect` | nothing |
| `forget_phone {id}` | nothing |
| `refresh_devices` | `AppState` |
| `install_cable` | nothing; runs the bundled VB-CABLE setup |
| `rename_cable_mic {original}` | `AppState`; `false` shows the microphone as "Frequency", `true` restores its name. Asks for elevation |
| `open_firewall` | `AppState`; Linux only. Lets UDP 47800 in from private networks, in ufw or firewalld, through `pkexec` |
| `start_recording` / `stop_recording` | nothing / path of a WAV file |
| `read_recording` | bytes of the last finished recording, to play it |
| `open_recordings` | nothing |
| `open_url {url}` | nothing; only VB-CABLE's site and GitHub |

Commands reject with a string error code: `pairing_unavailable` (also when the
PC has no local network),
`phone_not_found`, `bad_settings`, `save_failed`, `cable_not_bundled`,
`cable_cancelled`, `cable_failed`, `cable_restart_needed`, `cable_mic_missing`,
`cable_name_failed`, `firewall_cancelled`, `firewall_failed`, `not_connected`,
`already_recording`, `not_recording`, `recording_failed`, `no_recording`,
`recording_too_long`, `url_not_allowed`,
`open_failed`, `internal`. `install_cable` returns when the device exists.

Events: `state` (`AppState`, on
change), `levels` (`{peak_db, rms_db, clipping}`, 20 per second),
`paired` (`{id, name}`).

```ts
type AppState = {
  status: "starting" | "waiting" | "connecting" | "connected" | "no_cable" | "error"
  error: null | "port_in_use" | "device_lost" | "audio_failed" | "internal"
  version: string
  platform: "windows" | "linux"
  firewall: null | "ufw" | "firewalld" // on, and not opened from here yet
  tiling: boolean // this desktop places windows side by side, so floating_window matters
  pc_name: string
  phone: null | { id: string, name: string, battery: number | null }
  muted: boolean
  recording: boolean
  cable_installed: boolean
  cable_mic: null | { name: string, renamed: boolean } // as other programs show it; null = no such device
  stats: null | { latency_ms: number, loss_pct: number, jitter_ms: number,
    weak_signal: boolean } // the phone is too far from its router
  settings: {
    gain_db: number            // -20..20, default 0
    noise_suppression: boolean // default true
    studio: boolean            // default true; a file without it is from 0.2 and loses its gain_db
    voice: "natural" | "deep" | "high" | "feminine" | "anime" | "squirrel" | "giant"
      | "monster" | "robot" | "alien" | "radio" | "telephone" | "cave"
    voice_pitch: number        // -12..12 semitones on top of the voice's own, default 0
    voice_formant: number      // -6..6 semitones, default 0
    voice_intensity: number    // 0..100 percent, default 100
    buffer: "low" | "balanced" | "stable"
    output_device: string | null // null = automatic cable
    autostart: boolean
    close_to_tray: boolean
    floating_window: boolean   // default true
    theme: "system" | "light" | "dark"
    lang: "auto" | "es" | "en"
  }
  paired: { id: string, name: string, last_seen: number }[]
  output_devices: { id: string, name: string, is_cable: boolean }[]
}
```

`latency_ms` is an estimate (10 ms frame + half round trip + buffer + voice
changer + device block); the UI labels it as approximate. It leaves out what the phone's own
microphone path and the recording program add.

`levels` pauses while the window is hidden. `status` can be `no_cable` with a
phone connected. A chosen device that disappears gives `device_lost`; the app
never moves to another one by itself.

A text of the interface can have a version for one system: `key@linux` wins over
`key` there.

## Linux

`src/sound/linux.rs` talks to the sound server with PulseAudio's protocol, which
PipeWire speaks too, so there is one program for both.

- **Microphone.** `module-null-sink` makes an output that nobody hears,
  `frequency_output`, and `module-remap-source` a microphone that records it,
  `frequency_microphone`, shown as "Frequency". No driver, no administrator. They
  are made at the start, made again if the server restarts, and removed on quit.
  After a crash they stay until the session ends and the next run uses them.
- **Nothing else gets in.** The server picks that output for every program when the
  computer has no other, for example when Bluetooth headphones turn off. So the
  output has three channels, the voice goes only in the third (LFE), and the
  microphone records only that one. Stereo and mono sound stays in the first two.
  A surround programme could still be heard through its bass channel.
- **Nothing goes out.** The stream is opened with `DONT_MOVE`: if the output goes
  away the voice stops, and never moves to the speakers.
- **Defaults.** If the server switches to the new devices, the previous ones are
  put back.
- **Window.** Hyprland, Sway, i3 and the like place windows side by side, except
  those that can only have one size. `src/window.rs` gives ours a fixed size there,
  unless Settings says otherwise. They decide when the window appears, so a change
  hides it and shows it again.
- **Packages.** Built on Ubuntu 22.04 by `scripts/build-linux.sh`, so they need
  glibc 2.35. The AppImage carries WebKitGTK and GStreamer; the others use the system's.

## Android: service to UI

The UI only sees this Kotlin surface, in package `io.github.frequencymic.engine`.
The logic part implements it; the UI part must not touch JNI or `AudioRecord`.

```kotlin
enum class ConnStatus { Idle, Connecting, Connected, Reconnecting, Error }
enum class EngineError { MicBusy, MicDenied, NoWifi, PairingFailed, PairingExpired, BadQr, Internal }
enum class MicMode { Natural, Voice, Raw }   // MIC, VOICE_RECOGNITION, UNPROCESSED

data class PairedPc(val id: String, val name: String, val lastSeen: Long)
data class PairRequest(val pcName: String, val uri: String)
data class EngineState(
  val status: ConnStatus = ConnStatus.Idle,
  val error: EngineError? = null,
  val pcName: String? = null,
  val muted: Boolean = false,
  val rttMs: Int? = null,
  val lossPct: Float? = null,          // null with a PC from before 0.5
  val weakSignal: Boolean = false,
  val pcs: List<PairedPc> = emptyList(),
  val micMode: MicMode = MicMode.Natural,
  val rawSupported: Boolean = false,
)

interface FrequencyEngine {
  val state: StateFlow<EngineState>
  val level: StateFlow<Float>          // 0f..1f, for the live wave
  fun parseQr(text: String): PairRequest?   // null when it is not ours
  fun pair(request: PairRequest)
  fun connect(pcId: String)
  fun disconnect()
  fun setMuted(muted: Boolean)
  fun setMicMode(mode: MicMode)
  fun forget(pcId: String)
}
object EngineProvider { fun get(context: Context): FrequencyEngine }
```

`level` is the peak in dB, with -54..0 dBFS mapped to 0..1. `error` can be
`MicBusy` while `Connected`: another app or a call has the microphone, and it
clears by itself.

The app declares no analytics or ads and no permission beyond microphone,
camera (QR only), internet, network and Wi-Fi state, foreground service,
wake lock and notifications.

## Installer

Tauri NSIS, per machine, Spanish and English. It bundles the unmodified
VB-CABLE package (fetched by `scripts/fetch-vbcable.ps1`, never committed),
asks and installs it only when missing, adds a firewall rule for the app (UDP
47800, local subnet, private networks only), and offers a restart. It credits VB-CABLE as VB-Audio donationware
(www.vb-cable.com), as does the About screen. Uninstalling Frequency leaves
VB-CABLE in place, because other programs may use it.

### Microphone name

VB-CABLE's recording device reads "VB-Audio Virtual Cable (Frequency)" instead of
"CABLE Output (VB-Audio Virtual Cable)". Discord shows the part in brackets, the
adapter, large and on top, so that is where "Frequency" goes. Two properties of
that endpoint change: its description (`PKEY_Device_DeviceDesc`) and the stored
adapter name behind `PKEY_DeviceInterface_FriendlyName`. VB-Audio's name stays
visible, and `CABLE Input` is left alone because the app finds it by name.

- It is written with `IMMDevice::OpenPropertyStore(STGM_READWRITE)`, which
  Windows allows to administrators. No registry permissions are touched.
  Microsoft documents that access but also advises clients not to set these
  properties, and offers no other API, so the result is read back every time.
- The app's own exe does it, elevated and without a window:
  `--microphone-name=frequency`, `original` or `uninstall`. Exit codes: 0 done,
  1 failed, 2 no such device.
- The device is recognised by the adapter name, `VB-Audio Virtual Cable`, and its
  hardware id, `VBAudioVACWDM`, when Windows gives it. An adapter called
  "Frequency" only counts with that hardware id. Never by the description alone.
- The installer does it after every install or update when VB-CABLE is there
  (`--microphone-name=install`), except if the person restored the original name
  in Settings. The device may not exist until the restart, so Settings has a
  button for it and for the way back.
- The previous name is kept in `HKLM\SOFTWARE\io.github.frequencymic\OriginalNames`,
  by endpoint id. Uninstalling restores it, unless somebody has changed the name
  since then.
- The endpoint id does not change, so programs that remember the device by id
  keep it. Those that remember it by name need to have it chosen again.

VB-Audio's licensing page (vb-audio.com/Services/licensing.htm) allows embedding
the package in an installer, silently too, when its origin and donationware
nature are shown. The older text inside the package asks for the author's
agreement instead, so ask VB-Audio in writing before a wide release.
