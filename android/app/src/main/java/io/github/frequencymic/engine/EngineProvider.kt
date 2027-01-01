package io.github.frequencymic.engine

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioManager
import androidx.core.content.ContextCompat
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

object EngineProvider {
    @SuppressLint("StaticFieldLeak") // Holds the application, which lives as long as the process.
    @Volatile
    private var engine: Engine? = null

    fun get(context: Context): FrequencyEngine = engine(context)

    internal fun engine(context: Context): Engine = engine ?: synchronized(this) {
        engine ?: Engine(context.applicationContext).also { engine = it }
    }
}

/** What to connect to: a pairing code or a computer already known. */
internal sealed interface Goal {
    data class Pair(val code: String) : Goal
    data class Known(val pc: SavedPc) : Goal
}

/** Keeps the state the interface sees. The work happens in [MicService]. */
internal class Engine(private val context: Context) : FrequencyEngine {
    val store = Store(context)

    override val state = MutableStateFlow(
        EngineState(
            pcs = store.pcs.map(SavedPc::shown),
            micMode = store.micMode,
            rawSupported = context.getSystemService(AudioManager::class.java)
                .getProperty(AudioManager.PROPERTY_SUPPORT_AUDIO_SOURCE_UNPROCESSED) == "true",
        ),
    )
    override val level = MutableStateFlow(0f)

    /** Read by the service when it starts. */
    @Volatile
    var goal: Goal? = null
        private set

    override fun parseQr(text: String): PairRequest? =
        NativeBridge.codeName(text)?.let { PairRequest(pcName = it, uri = text) }

    override fun pair(request: PairRequest) {
        if (parseQr(request.uri) == null) return fail(EngineError.BadQr)
        begin(Goal.Pair(request.uri), request.pcName)
    }

    override fun connect(pcId: String) {
        val pc = store.pcs.find { it.id == pcId } ?: return
        begin(Goal.Known(pc), pc.name)
    }

    private fun begin(goal: Goal, name: String) {
        if (!mayRecord()) return fail(EngineError.MicDenied)
        this.goal = goal
        state.update { it.copy(status = ConnStatus.Connecting, error = null, pcName = name, muted = false, rttMs = null, lossPct = null) }
        try {
            ContextCompat.startForegroundService(context, MicService.intent(context, MicService.START))
        } catch (_: IllegalStateException) {
            // Android refuses to start it from the background.
            fail(EngineError.Internal)
        }
    }

    override fun disconnect() {
        goal = null
        level.value = 0f
        state.update { it.copy(status = ConnStatus.Idle, error = null, pcName = null, muted = false, rttMs = null, lossPct = null) }
        MicService.running?.finish()
    }

    override fun setMuted(muted: Boolean) {
        MicService.running?.setMuted(muted)
    }

    override fun setMicMode(mode: MicMode) {
        store.micMode = mode
        state.update { it.copy(micMode = mode) }
        MicService.running?.micModeChanged()
    }

    override fun forget(pcId: String) {
        val current = goal
        if (current is Goal.Known && current.pc.id == pcId || connectedId == pcId) disconnect()
        savePcs(store.pcs.filter { it.id != pcId })
    }

    @Volatile
    var connectedId: String? = null

    fun fail(error: EngineError) {
        goal = null
        level.value = 0f
        state.update { it.copy(status = ConnStatus.Error, error = error, rttMs = null, lossPct = null) }
    }

    fun savePcs(pcs: List<SavedPc>) {
        store.pcs = pcs
        state.update { it.copy(pcs = pcs.map(SavedPc::shown)) }
    }

    fun mayRecord() = ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
        PackageManager.PERMISSION_GRANTED
}

private fun SavedPc.shown() = PairedPc(id, name, lastSeen)
