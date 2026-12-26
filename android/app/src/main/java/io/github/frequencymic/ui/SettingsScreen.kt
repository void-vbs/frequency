package io.github.frequencymic.ui

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.frequencymic.BuildConfig
import io.github.frequencymic.R
import io.github.frequencymic.engine.EngineState
import io.github.frequencymic.engine.MicMode

enum class ThemeChoice { System, Light, Dark }

@Composable
fun micModes(rawSupported: Boolean) = listOf(
    Option(MicMode.Natural, stringResource(R.string.mode_natural), stringResource(R.string.mode_natural_help)),
    Option(MicMode.Voice, stringResource(R.string.mode_voice), stringResource(R.string.mode_voice_help)),
    Option(
        MicMode.Raw, stringResource(R.string.mode_raw),
        stringResource(if (rawSupported) R.string.mode_raw_help else R.string.mode_raw_unavailable), rawSupported,
    ),
)

@Composable
fun SettingsScreen(
    state: EngineState,
    theme: ThemeChoice,
    onTheme: (ThemeChoice) -> Unit,
    onMicMode: (MicMode) -> Unit,
    onForget: (String) -> Unit,
    onPair: () -> Unit,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    var forgetting by rememberSaveable { mutableStateOf<String?>(null) }

    Column(Modifier.fillMaxSize().safeDrawingPadding(), horizontalAlignment = Alignment.CenterHorizontally) {
        ScreenHeader(stringResource(R.string.settings), onBack)
        Column(
            Modifier.verticalScroll(rememberScrollState()).widthIn(max = 640.dp).padding(horizontal = 16.dp).padding(bottom = 32.dp),
        ) {
            Section(stringResource(R.string.mode_title))
            Panel { RadioList(micModes(state.rawSupported), state.micMode, onMicMode) }

            Section(stringResource(R.string.saved_pcs))
            Panel {
                if (state.pcs.isEmpty()) {
                    Text(stringResource(R.string.pcs_none), Modifier.padding(16.dp), color = palette.textMuted, style = MaterialTheme.typography.bodyMedium)
                }
                state.pcs.forEach { pc ->
                    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                        Icon(painterResource(R.drawable.ic_monitor), null, tint = palette.textMuted)
                        Column(Modifier.weight(1f)) {
                            Text(pc.name, style = MaterialTheme.typography.titleSmall)
                            if (pc.lastSeen > 0) {
                                val seen = DateUtils.getRelativeTimeSpanString(pc.lastSeen).toString()
                                Text(stringResource(R.string.last_seen, seen), color = palette.textMuted, style = MaterialTheme.typography.bodySmall)
                            }
                        }
                        val label = stringResource(R.string.forget_label, pc.name)
                        QuietButton(stringResource(R.string.forget), { forgetting = pc.id }, Modifier.semantics { contentDescription = label })
                    }
                    HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = palette.line)
                }
                QuietButton(stringResource(if (state.pcs.isEmpty()) R.string.scan_code else R.string.pair_other), onPair, Modifier.padding(4.dp), R.drawable.ic_qr)
            }

            Section(stringResource(R.string.theme))
            Panel {
                RadioList(
                    listOf(
                        Option(ThemeChoice.System, stringResource(R.string.theme_system)),
                        Option(ThemeChoice.Light, stringResource(R.string.theme_light)),
                        Option(ThemeChoice.Dark, stringResource(R.string.theme_dark)),
                    ),
                    theme, onTheme,
                )
            }

            Section(stringResource(R.string.about))
            Panel {
                Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
                    Text(stringResource(R.string.version, BuildConfig.VERSION_NAME), style = MaterialTheme.typography.titleSmall)
                    Text(stringResource(R.string.about_body), style = MaterialTheme.typography.bodyMedium)
                    Text(stringResource(R.string.about_licences), color = palette.textMuted, style = MaterialTheme.typography.bodySmall)
                }
                QuietButton(stringResource(R.string.about_source), { context.openUrl(REPO_URL) }, Modifier.padding(4.dp), R.drawable.ic_external_link)
            }
        }
    }

    state.pcs.find { it.id == forgetting }?.let { pc ->
        AlertDialog(
            onDismissRequest = { forgetting = null },
            title = { Text(stringResource(R.string.forget_title, pc.name)) },
            text = { Text(stringResource(R.string.forget_body)) },
            confirmButton = { QuietButton(stringResource(R.string.forget), { onForget(pc.id); forgetting = null }, colour = palette.danger) },
            dismissButton = { QuietButton(stringResource(R.string.cancel), { forgetting = null }, colour = palette.text) },
        )
    }
}

@Composable
private fun Section(title: String) =
    Text(title, Modifier.padding(top = 24.dp, bottom = 8.dp).semantics { heading() }, style = MaterialTheme.typography.titleMedium)
