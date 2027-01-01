package io.github.frequencymic.engine

import kotlinx.coroutines.flow.StateFlow

enum class ConnStatus { Idle, Connecting, Connected, Reconnecting, Error }
enum class EngineError { MicBusy, MicDenied, NoWifi, PairingFailed, PairingExpired, BadQr, Internal }

/** Which Android audio source is used: MIC, VOICE_RECOGNITION or UNPROCESSED. */
enum class MicMode { Natural, Voice, Raw }

data class PairedPc(val id: String, val name: String, val lastSeen: Long)
data class PairRequest(val pcName: String, val uri: String)
data class EngineState(
    val status: ConnStatus = ConnStatus.Idle,
    val error: EngineError? = null,
    val pcName: String? = null,
    val muted: Boolean = false,
    val rttMs: Int? = null,
    /** Sound that the computer had to make up, in percent. Null when it does not tell. */
    val lossPct: Float? = null,
    val weakSignal: Boolean = false,
    val pcs: List<PairedPc> = emptyList(),
    val micMode: MicMode = MicMode.Natural,
    val rawSupported: Boolean = false,
)

/** The only thing the interface sees. The contract is in docs/ARCHITECTURE.md. */
interface FrequencyEngine {
    val state: StateFlow<EngineState>

    /** 0f..1f, for the live wave. */
    val level: StateFlow<Float>

    /** Null when the text is not a Frequency code. */
    fun parseQr(text: String): PairRequest?
    fun pair(request: PairRequest)
    fun connect(pcId: String)
    fun disconnect()
    fun setMuted(muted: Boolean)
    fun setMicMode(mode: MicMode)
    fun forget(pcId: String)
}
