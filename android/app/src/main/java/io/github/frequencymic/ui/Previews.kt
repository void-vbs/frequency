package io.github.frequencymic.ui

import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.tooling.preview.PreviewParameter
import androidx.compose.ui.tooling.preview.PreviewParameterProvider
import io.github.frequencymic.engine.ConnStatus
import io.github.frequencymic.engine.EngineError
import io.github.frequencymic.engine.EngineState
import io.github.frequencymic.engine.FrequencyEngine
import io.github.frequencymic.engine.MicMode
import io.github.frequencymic.engine.PairRequest
import io.github.frequencymic.engine.PairedPc
import kotlinx.coroutines.flow.MutableStateFlow

/** Stands in for the real engine in previews. It only changes its own state. */
private class FakeEngine(initial: EngineState, volume: Float = 0.7f) : FrequencyEngine {
    override val state = MutableStateFlow(initial)
    override val level = MutableStateFlow(volume)
    override fun parseQr(text: String) = if (text.startsWith("frequency://pair")) PairRequest("ESCRITORIO", text) else null
    override fun pair(request: PairRequest) = connected(request.pcName)
    override fun connect(pcId: String) = connected(state.value.pcs.first { it.id == pcId }.name)
    override fun disconnect() { state.value = state.value.copy(status = ConnStatus.Idle, error = null, pcName = null) }
    override fun setMuted(muted: Boolean) { state.value = state.value.copy(muted = muted) }
    override fun setMicMode(mode: MicMode) { state.value = state.value.copy(micMode = mode) }
    override fun forget(pcId: String) { state.value = state.value.copy(pcs = state.value.pcs.filter { it.id != pcId }) }
    private fun connected(name: String) { state.value = state.value.copy(status = ConnStatus.Connected, error = null, pcName = name, rttMs = 12) }
}

private val pcs = listOf(PairedPc("a", "ESCRITORIO", 0), PairedPc("b", "Laptop del estudio con un nombre largo", 0))
private val live = EngineState(ConnStatus.Connected, pcName = "ESCRITORIO", rttMs = 12, pcs = pcs)

private class States : PreviewParameterProvider<EngineState> {
    override val values = sequenceOf(
        EngineState(),
        EngineState(pcs = pcs.take(1)),
        EngineState(pcs = pcs),
        EngineState(ConnStatus.Connecting, pcName = "ESCRITORIO", pcs = pcs),
        live,
        live.copy(muted = true),
        live.copy(error = EngineError.MicBusy),
        live.copy(status = ConnStatus.Reconnecting, rttMs = null),
    ) + EngineError.entries.asSequence().map { EngineState(ConnStatus.Error, it, "ESCRITORIO", pcs = pcs) }
}

@Composable
private fun Frame(dark: Boolean, engine: FrequencyEngine, content: @Composable (HomeActions) -> Unit) = FrequencyTheme(dark) {
    Surface(color = palette.bg, contentColor = palette.text) {
        content(HomeActions({}, engine::connect, engine::disconnect, engine::setMuted, engine::setMicMode, {}, {}))
    }
}

@Preview(name = "Light", locale = "es", widthDp = 400, heightDp = 860)
@Composable
private fun HomeLight(@PreviewParameter(States::class) state: EngineState) {
    val engine = FakeEngine(state)
    Frame(false, engine) { HomeScreen(state, engine.level, Access.Granted, it) }
}

@Preview(name = "Dark", widthDp = 400, heightDp = 860)
@Composable
private fun HomeDark(@PreviewParameter(States::class) state: EngineState) {
    val engine = FakeEngine(state)
    Frame(true, engine) { HomeScreen(state, engine.level, Access.Granted, it) }
}

@Preview(name = "Large text", locale = "es", widthDp = 360, heightDp = 1100, fontScale = 2f)
@Preview(name = "Landscape", locale = "es", widthDp = 800, heightDp = 380)
@Composable
private fun HomeLive() {
    val engine = FakeEngine(live)
    Frame(false, engine) { HomeScreen(live, engine.level, Access.Granted, it) }
}

@Preview(name = "Microphone blocked", locale = "es", widthDp = 400, heightDp = 860)
@Composable
private fun HomeBlocked() {
    val state = EngineState(pcs = pcs)
    val engine = FakeEngine(state)
    Frame(false, engine) { HomeScreen(state, engine.level, Access.Blocked, it) }
}

@Preview(name = "Settings", locale = "es", widthDp = 400, heightDp = 1200)
@Composable
private fun SettingsPreview() {
    val engine = FakeEngine(live)
    Frame(true, engine) { SettingsScreen(live, ThemeChoice.System, {}, {}, {}, {}, {}) }
}
