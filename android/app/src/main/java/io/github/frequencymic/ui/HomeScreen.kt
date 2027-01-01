package io.github.frequencymic.ui

import androidx.annotation.StringRes
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.frequencymic.R
import io.github.frequencymic.engine.ConnStatus
import io.github.frequencymic.engine.EngineError
import io.github.frequencymic.engine.EngineState
import io.github.frequencymic.engine.MicMode
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** The level is decibels from -54 to 0 mapped to 0..1. */
const val CLIPPING_LEVEL = 0.995f
private const val LOW_LEVEL = 0.33f
private const val QUIET_LEVEL = 0.04f

class HomeActions(
    val scan: () -> Unit,
    val connect: (String) -> Unit,
    val disconnect: () -> Unit,
    val setMuted: (Boolean) -> Unit,
    val setMicMode: (MicMode) -> Unit,
    val allowMic: () -> Unit,
    val openSettings: () -> Unit,
)

/** [mic] is Denied or Blocked only after the user tried to connect without the permission. */
@Composable
fun HomeScreen(state: EngineState, level: StateFlow<Float>, mic: Access, actions: HomeActions) {
    BoxWithConstraints(Modifier.fillMaxSize().safeDrawingPadding()) {
        val wide = maxWidth > maxHeight && maxWidth >= 560.dp
        val height = maxHeight
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.app_name), Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                IconButton(actions.openSettings) { Icon(painterResource(R.drawable.ic_settings), stringResource(R.string.settings)) }
            }
            val content = Modifier.padding(horizontal = 16.dp).padding(bottom = 24.dp)
            val context = LocalContext.current
            when {
                mic == Access.Denied || mic == Access.Blocked || state.error == EngineError.MicDenied -> {
                    val blocked = mic == Access.Blocked
                    Notice(
                        R.drawable.ic_mic_off, stringResource(R.string.mic_title),
                        stringResource(if (blocked) R.string.mic_blocked else R.string.mic_body), content,
                    ) {
                        if (blocked) MainButton(stringResource(R.string.open_settings), context::openAppSettings, Modifier.fillMaxWidth())
                        else MainButton(stringResource(R.string.mic_allow), actions.allowMic, Modifier.fillMaxWidth())
                        QuietButton(stringResource(R.string.not_now), actions.disconnect, Modifier.fillMaxWidth())
                    }
                }
                state.status == ConnStatus.Error -> ErrorNotice(state, actions, content)
                state.status == ConnStatus.Idle && state.pcs.isEmpty() -> Welcome(actions.scan, content)
                wide -> Row(content.fillMaxWidth(), Arrangement.spacedBy(16.dp)) {
                    LivePanel(state, level, actions, (height * 0.38f).coerceIn(136.dp, 300.dp), Modifier.weight(1.3f))
                    Column(Modifier.weight(1f)) { Below(state, actions) }
                }
                else -> Column(content, Arrangement.spacedBy(16.dp)) {
                    LivePanel(state, level, actions, (height * 0.38f).coerceIn(190.dp, 360.dp), Modifier)
                    Below(state, actions)
                }
            }
        }
    }
}

/** With very large text a name and a button do not fit side by side. */
@Composable
private fun largeText() = LocalDensity.current.fontScale >= 1.4f

@Composable
private fun Welcome(onScan: () -> Unit, modifier: Modifier) {
    Column(modifier.widthIn(max = 560.dp), Arrangement.spacedBy(16.dp)) {
        val silence = remember { MutableStateFlow(0f) }
        Dial(silence, DialMode.Resting, 0.dp, Modifier.fillMaxWidth().height(112.dp))
        Text(
            stringResource(R.string.welcome_title), Modifier.semantics { heading() },
            style = MaterialTheme.typography.displaySmall,
        )
        Text(stringResource(R.string.welcome_body), style = MaterialTheme.typography.bodyLarge)
        Column(Modifier.padding(vertical = 8.dp), Arrangement.spacedBy(14.dp)) {
            listOf(R.string.welcome_step1, R.string.welcome_step2, R.string.welcome_step3).forEachIndexed { index, step ->
                Row(Modifier.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(14.dp)) {
                    Text("${index + 1}", color = palette.accentInk, style = MaterialTheme.typography.titleLarge)
                    Text(stringResource(step), style = MaterialTheme.typography.bodyLarge)
                }
            }
        }
        MainButton(stringResource(R.string.scan_code), onScan, Modifier.fillMaxWidth(), R.drawable.ic_qr)
        Text(stringResource(R.string.welcome_permissions), color = palette.textMuted, style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
private fun ErrorNotice(state: EngineState, actions: HomeActions, modifier: Modifier) {
    val context = LocalContext.current
    val last = (state.pcs.find { it.name == state.pcName } ?: state.pcs.maxByOrNull { it.lastSeen })?.id
    val retry = { if (last != null) actions.connect(last) else actions.scan() }

    @Composable
    fun notice(icon: Int, @StringRes title: Int, @StringRes body: Int, buttons: @Composable () -> Unit) =
        Notice(icon, stringResource(title), stringResource(body), modifier) {
            buttons()
            QuietButton(stringResource(R.string.cancel), actions.disconnect, Modifier.fillMaxWidth())
        }

    @Composable
    fun main(@StringRes text: Int, icon: Int? = null, onClick: () -> Unit) =
        MainButton(stringResource(text), onClick, Modifier.fillMaxWidth(), icon)

    when (state.error) {
        EngineError.MicBusy -> notice(R.drawable.ic_mic_off, R.string.err_mic_busy_title, R.string.err_mic_busy_body) {
            main(R.string.retry, R.drawable.ic_refresh, retry)
        }
        EngineError.NoWifi -> notice(R.drawable.ic_wifi_off, R.string.err_wifi_title, R.string.err_wifi_body) {
            main(R.string.retry, R.drawable.ic_refresh, retry)
            SecondButton(stringResource(R.string.open_wifi), context::openWifiSettings, Modifier.fillMaxWidth())
        }
        EngineError.PairingFailed -> notice(R.drawable.ic_link_off, R.string.err_pair_title, R.string.err_pair_body) {
            main(R.string.scan_code, R.drawable.ic_qr, actions.scan)
        }
        EngineError.PairingExpired -> notice(R.drawable.ic_qr, R.string.err_expired_title, R.string.err_expired_body) {
            main(R.string.scan_code, R.drawable.ic_qr, actions.scan)
        }
        EngineError.BadQr -> notice(R.drawable.ic_qr, R.string.err_qr_title, R.string.err_qr_body) {
            main(R.string.scan_code, R.drawable.ic_qr, actions.scan)
        }
        else -> notice(R.drawable.ic_alert, R.string.err_internal_title, R.string.err_internal_body) {
            main(R.string.retry, R.drawable.ic_refresh, retry)
        }
    }
}

/** The lamp: it fills with light only while the voice really leaves the phone. */
@Composable
private fun LivePanel(state: EngineState, level: StateFlow<Float>, actions: HomeActions, dialHeight: Dp, modifier: Modifier) {
    val connected = state.status == ConnStatus.Connected
    // Another app holds the microphone: still connected, but no voice leaves the phone.
    val busy = connected && !state.muted && state.error == EngineError.MicBusy
    val live = connected && !state.muted && !busy
    val muted = connected && state.muted
    val colours = palette
    val still = rememberReducedMotion()
    val lamp by animateFloatAsState(if (live) 1f else 0f, tween(if (still || !live) 0 else 420), label = "lamp")
    val ink = when {
        live -> colours.liveText
        connected -> colours.mutedText
        else -> colours.text
    }
    val shape = MaterialTheme.shapes.extraLarge
    val fontScale = LocalDensity.current.fontScale.coerceIn(1f, 1.3f)
    val knob = (if (dialHeight < 180.dp) 112.dp else 136.dp) * fontScale
    val pcName = state.pcName ?: stringResource(R.string.your_pc)

    val title = when (state.status) {
        ConnStatus.Connected -> stringResource(if (muted) R.string.muted_title else if (busy) R.string.err_mic_busy_title else R.string.live_title)
        ConnStatus.Connecting -> stringResource(R.string.connecting_title, pcName)
        ConnStatus.Reconnecting -> stringResource(R.string.reconnecting_title)
        else -> stringResource(R.string.idle_title)
    }
    Column(
        modifier.fillMaxWidth().clip(shape)
            .background(if (connected) colours.muted else colours.surface)
            .drawBehind {
                val width = size.width * lamp
                if (width > 0) drawRect(colours.live, Offset((size.width - width) / 2, 0f), Size(width, size.height))
            }
            .then(if (connected) Modifier else Modifier.border(1.dp, colours.line, shape)),
    ) {
        Column(Modifier.padding(start = 24.dp, end = 24.dp, top = 24.dp, bottom = 12.dp).heightIn(min = 84.dp)) {
            Text(
                title, Modifier.semantics { heading(); liveRegion = LiveRegionMode.Polite },
                color = ink, style = MaterialTheme.typography.headlineMedium,
            )
            Spacer(Modifier.height(8.dp))
            when {
                live -> Verdict(level, ink)
                else -> Text(
                    stringResource(
                        when (state.status) {
                            ConnStatus.Connected -> if (busy) R.string.mic_busy_live else R.string.muted_body
                            ConnStatus.Connecting -> R.string.connecting_body
                            ConnStatus.Reconnecting -> R.string.reconnecting_body
                            else -> R.string.idle_body
                        },
                    ),
                    color = ink, style = MaterialTheme.typography.bodyLarge,
                )
            }
        }
        Box(Modifier.fillMaxWidth().height(maxOf(dialHeight, knob + 32.dp)), Alignment.Center) {
            val mode = when {
                live -> DialMode.Live
                connected -> DialMode.Muted
                state.status == ConnStatus.Idle -> DialMode.Resting
                else -> DialMode.Searching
            }
            Dial(level, mode, if (connected) knob / 2 + 8.dp else 0.dp, Modifier.fillMaxSize())
            if (connected) Knob(state.muted, live, knob, actions.setMuted)
        }
        if (connected) {
            val large = largeText()
            Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 16.dp), Arrangement.spacedBy(12.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(painterResource(R.drawable.ic_monitor), null, tint = ink)
                    Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}) {
                        Text(stringResource(R.string.connected_to), color = ink, style = MaterialTheme.typography.bodySmall)
                        Text(pcName, color = ink, style = MaterialTheme.typography.titleSmall)
                    }
                    if (!large) SecondButton(stringResource(R.string.disconnect), actions.disconnect, colour = ink, border = ink)
                }
                if (large) SecondButton(stringResource(R.string.disconnect), actions.disconnect, Modifier.fillMaxWidth(), colour = ink, border = ink)
            }
        } else {
            Spacer(Modifier.height(16.dp))
        }
    }
}

private enum class Hearing(@StringRes val text: Int) {
    Quiet(R.string.live_quiet), Low(R.string.live_low), Good(R.string.live_good), Clipping(R.string.live_clipping)
}

/** Turns the level into one of four sentences. Slow on purpose, so the text does not flicker. */
@Composable
private fun Verdict(level: StateFlow<Float>, ink: Color) {
    var hearing by remember { mutableStateOf(Hearing.Quiet) }
    LaunchedEffect(level) {
        val recent = FloatArray(60) // 3 seconds
        var i = 0
        var clippedFor = 0
        while (true) {
            val now = level.value
            recent[i++ % recent.size] = now
            clippedFor = if (now >= CLIPPING_LEVEL) 60 else maxOf(0, clippedFor - 1)
            val loudest = recent.max()
            if (clippedFor > 0 || i % 10 == 0) {
                hearing = when {
                    clippedFor > 0 -> Hearing.Clipping
                    loudest < QUIET_LEVEL -> Hearing.Quiet
                    loudest < LOW_LEVEL -> Hearing.Low
                    else -> Hearing.Good
                }
            }
            delay(50)
        }
    }
    val warn = hearing == Hearing.Clipping
    val row = if (warn) Modifier.clip(MaterialTheme.shapes.medium).background(palette.liveText).padding(horizontal = 12.dp, vertical = 6.dp) else Modifier
    val colour = if (warn) palette.live else ink
    Row(row, Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        if (warn || hearing == Hearing.Low) Icon(painterResource(R.drawable.ic_alert), null, Modifier.size(20.dp), tint = colour)
        Text(stringResource(hearing.text), color = colour, style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable
private fun Knob(muted: Boolean, lit: Boolean, size: Dp, onMuted: (Boolean) -> Unit) {
    val haptics = LocalHapticFeedback.current
    val label = stringResource(if (muted) R.string.unmute_label else R.string.mute_label)
    val now = stringResource(if (muted) R.string.state_muted else R.string.state_on_air)
    Surface(
        onClick = {
            haptics.performHapticFeedback(if (muted) HapticFeedbackType.ToggleOn else HapticFeedbackType.ToggleOff)
            onMuted(!muted)
        },
        modifier = Modifier.size(size).semantics { contentDescription = label; stateDescription = now },
        shape = CircleShape,
        color = if (lit) palette.liveText else palette.mutedText,
        contentColor = if (lit) Color.White else palette.liveText,
    ) {
        Column(Modifier.padding(12.dp), Arrangement.Center, Alignment.CenterHorizontally) {
            Icon(painterResource(if (muted) R.drawable.ic_mic_off else R.drawable.ic_mic), null, Modifier.size(44.dp))
            Text(
                stringResource(if (muted) R.string.unmute else R.string.mute), maxLines = 1,
                autoSize = TextAutoSize.StepBased(minFontSize = 12.sp, maxFontSize = 17.sp),
                style = MaterialTheme.typography.labelLarge,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Below(state: EngineState, actions: HomeActions) {
    var choosing by rememberSaveable { mutableStateOf(false) }
    val modes = micModes(state.rawSupported)
    when (state.status) {
        ConnStatus.Connected -> Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Panel {
                Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    val rtt = state.rttMs
                    val loss = state.lossPct ?: 0f
                    val (text, tint, icon) = when {
                        rtt == null -> Triple(R.string.quality_measuring, palette.textMuted, R.drawable.ic_wifi)
                        rtt < 40 && loss <= 1f -> Triple(R.string.quality_good, palette.ok, R.drawable.ic_wifi)
                        // Going closer to the router only helps when the signal is the problem.
                        state.weakSignal -> Triple(R.string.quality_weak, palette.warn, R.drawable.ic_alert)
                        rtt < 120 && loss <= 5f -> Triple(R.string.quality_fair, palette.warn, R.drawable.ic_wifi)
                        else -> Triple(R.string.quality_poor, palette.warn, R.drawable.ic_alert)
                    }
                    Icon(painterResource(icon), null, tint = tint)
                    Text(stringResource(text), Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
                    if (rtt != null) Text("$rtt ms", color = palette.textMuted, style = ScaleText)
                }
                HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = palette.line)
                Row(
                    Modifier.fillMaxWidth().clickable { choosing = true }.heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 12.dp),
                    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                ) {
                    Icon(painterResource(R.drawable.ic_mic), null, tint = palette.textMuted)
                    Column(Modifier.weight(1f)) {
                        Text(stringResource(R.string.mode_title), color = palette.textMuted, style = MaterialTheme.typography.bodySmall)
                        Text(modes.first { it.value == state.micMode }.label, style = MaterialTheme.typography.titleSmall)
                    }
                    Icon(painterResource(R.drawable.ic_chevron), null, tint = palette.textMuted)
                }
            }
            Text(stringResource(R.string.screen_off), Modifier.padding(horizontal = 8.dp), color = palette.textMuted, style = MaterialTheme.typography.bodySmall)
        }
        ConnStatus.Connecting -> SecondButton(stringResource(R.string.cancel), actions.disconnect, Modifier.fillMaxWidth())
        ConnStatus.Reconnecting -> SecondButton(stringResource(R.string.stop_trying), actions.disconnect, Modifier.fillMaxWidth())
        else -> Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (state.pcs.size == 1) {
                val pc = state.pcs.first()
                MainButton(stringResource(R.string.connect_to, pc.name), { actions.connect(pc.id) }, Modifier.fillMaxWidth())
            } else {
                Text(stringResource(R.string.saved_pcs), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
                Panel {
                    state.pcs.sortedByDescending { it.lastSeen }.forEachIndexed { index, pc ->
                        if (index > 0) HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = palette.line)
                        val action = stringResource(R.string.connect)
                        Row(
                            Modifier.fillMaxWidth().clickable(onClickLabel = action) { actions.connect(pc.id) }.heightIn(min = 60.dp).padding(horizontal = 16.dp, vertical = 12.dp),
                            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                        ) {
                            Icon(painterResource(R.drawable.ic_monitor), null, tint = palette.textMuted)
                            Text(pc.name, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
                            if (largeText()) Icon(painterResource(R.drawable.ic_chevron), null, tint = palette.accentInk)
                            else Text(action, color = palette.accentInk, style = MaterialTheme.typography.labelLarge)
                        }
                    }
                }
            }
            QuietButton(stringResource(R.string.pair_other), actions.scan, Modifier.fillMaxWidth(), R.drawable.ic_qr)
        }
    }
    if (choosing) {
        ModalBottomSheet(onDismissRequest = { choosing = false }, containerColor = palette.surfaceRaised) {
            Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
                Text(
                    stringResource(R.string.mode_title), Modifier.padding(horizontal = 16.dp, vertical = 8.dp).semantics { heading() },
                    style = MaterialTheme.typography.titleLarge,
                )
                RadioList(modes, state.micMode, { actions.setMicMode(it); choosing = false })
            }
        }
    }
}
