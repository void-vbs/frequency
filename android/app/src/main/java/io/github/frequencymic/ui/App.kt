package io.github.frequencymic.ui

import android.Manifest
import android.content.Context
import android.os.Build
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.core.content.edit
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.frequencymic.R
import io.github.frequencymic.engine.FrequencyEngine

private enum class Screen { Home, Scan, Settings }

private const val PREFS = "ui"
private const val THEME = "theme"

@Composable
fun FrequencyApp(engine: FrequencyEngine, link: String?, onLinkHandled: () -> Unit) {
    val prefs = LocalContext.current.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    var theme by remember {
        mutableStateOf(ThemeChoice.entries.find { it.name == prefs.getString(THEME, null) } ?: ThemeChoice.System)
    }
    val dark = when (theme) {
        ThemeChoice.System -> isSystemInDarkTheme()
        ThemeChoice.Light -> false
        ThemeChoice.Dark -> true
    }
    SystemBars(dark)
    FrequencyTheme(dark) {
        Surface(Modifier.fillMaxSize(), color = palette.bg, contentColor = palette.text) {
            Screens(engine, link, onLinkHandled, theme) {
                theme = it
                prefs.edit { putString(THEME, it.name) }
            }
        }
    }
}

@Composable
private fun Screens(engine: FrequencyEngine, link: String?, onLinkHandled: () -> Unit, theme: ThemeChoice, onTheme: (ThemeChoice) -> Unit) {
    val state by engine.state.collectAsStateWithLifecycle()
    var screen by rememberSaveable { mutableStateOf(Screen.Home) }
    var unknownLink by rememberSaveable { mutableStateOf(false) }

    // What the user asked for while the microphone permission was missing: a code or a saved computer.
    // Not saved to disk: the code carries a one-time token.
    var pendingCode by remember { mutableStateOf<String?>(null) }
    var pendingPc by rememberSaveable { mutableStateOf<String?>(null) }
    var askedMic by rememberSaveable { mutableStateOf(false) }

    fun start() {
        val code = pendingCode?.let(engine::parseQr)
        val pc = pendingPc
        pendingCode = null
        pendingPc = null
        askedMic = false
        if (code != null) engine.pair(code) else if (pc != null) engine.connect(pc)
    }

    // The notification shows that the microphone is on and lets the user mute, so it is asked for here.
    val extra = if (Build.VERSION.SDK_INT >= 33) listOf(Manifest.permission.POST_NOTIFICATIONS) else emptyList()
    val mic = rememberPermission(Manifest.permission.RECORD_AUDIO, extra) { granted -> if (granted) start() else askedMic = true }

    fun begin(code: String? = null, pc: String? = null) {
        pendingCode = code
        pendingPc = pc
        screen = Screen.Home
        if (mic.granted) start() else mic.request()
    }

    BackHandler(screen != Screen.Home) { screen = Screen.Home }
    when (screen) {
        Screen.Home -> HomeScreen(
            state, engine.level, if (askedMic) mic.access else Access.Granted,
            HomeActions(
                scan = { screen = Screen.Scan },
                connect = { begin(pc = it) },
                disconnect = {
                    askedMic = false
                    pendingCode = null
                    pendingPc = null
                    engine.disconnect()
                },
                setMuted = engine::setMuted,
                setMicMode = engine::setMicMode,
                allowMic = mic::request,
                openSettings = { screen = Screen.Settings },
            ),
        )
        Screen.Scan -> ScanScreen(
            onCode = { text -> (engine.parseQr(text) != null).also { ours -> if (ours) begin(code = text) } },
            onBack = { screen = Screen.Home },
        )
        Screen.Settings -> SettingsScreen(
            state, theme, onTheme, engine::setMicMode, engine::forget,
            onPair = { screen = Screen.Scan }, onBack = { screen = Screen.Home },
        )
    }

    // The permission may arrive from the Android settings instead of the dialog.
    if (askedMic && mic.granted) DisposableEffect(Unit) { start(); onDispose {} }

    if (link != null) {
        val request = remember(link) { engine.parseQr(link) }
        if (request == null) {
            DisposableEffect(link) { unknownLink = true; onLinkHandled(); onDispose {} }
        } else {
            AlertDialog(
                onDismissRequest = onLinkHandled,
                title = { Text(stringResource(R.string.link_title, request.pcName), maxLines = 4, overflow = TextOverflow.Ellipsis) },
                text = { Text(stringResource(R.string.link_body)) },
                confirmButton = { QuietButton(stringResource(R.string.link_action), { onLinkHandled(); begin(code = link) }) },
                dismissButton = { QuietButton(stringResource(R.string.cancel), onLinkHandled, colour = palette.text) },
            )
        }
    }
    if (unknownLink) {
        AlertDialog(
            onDismissRequest = { unknownLink = false },
            title = { Text(stringResource(R.string.err_qr_title)) },
            text = { Text(stringResource(R.string.err_qr_body)) },
            confirmButton = { QuietButton(stringResource(R.string.scan_code), { unknownLink = false; screen = Screen.Scan }) },
            dismissButton = { QuietButton(stringResource(R.string.cancel), { unknownLink = false }, colour = palette.text) },
        )
    }
}

/** The clock and the gesture bar follow the theme of the app, not only the one of the system. */
@Composable
private fun SystemBars(dark: Boolean) {
    val activity = LocalActivity.current as? ComponentActivity ?: return
    DisposableEffect(dark) {
        val clear = Color.Transparent.toArgb()
        val style = SystemBarStyle.auto(clear, clear) { dark }
        activity.enableEdgeToEdge(style, style)
        onDispose {}
    }
}
