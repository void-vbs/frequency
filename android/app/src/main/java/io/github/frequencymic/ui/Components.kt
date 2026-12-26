package io.github.frequencymic.ui

import androidx.annotation.DrawableRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.github.frequencymic.R

@Composable
fun MainButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, @DrawableRes icon: Int? = null) {
    Button(onClick, modifier.heightIn(min = 56.dp), shape = MaterialTheme.shapes.medium) { ButtonBody(text, icon) }
}

@Composable
fun SecondButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    @DrawableRes icon: Int? = null,
    colour: Color = palette.text,
    border: Color = palette.lineStrong,
) {
    OutlinedButton(
        onClick, modifier.heightIn(min = 48.dp), shape = MaterialTheme.shapes.medium,
        colors = ButtonDefaults.outlinedButtonColors(contentColor = colour), border = BorderStroke(1.dp, border),
    ) { ButtonBody(text, icon) }
}

@Composable
fun QuietButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, @DrawableRes icon: Int? = null, colour: Color = palette.accentInk) {
    TextButton(
        onClick, modifier.heightIn(min = 48.dp), shape = MaterialTheme.shapes.medium,
        colors = ButtonDefaults.textButtonColors(contentColor = colour),
    ) { ButtonBody(text, icon) }
}

@Composable
private fun ButtonBody(text: String, @DrawableRes icon: Int?) {
    if (icon != null) Icon(painterResource(icon), null, Modifier.padding(end = 8.dp).size(22.dp))
    Text(text)
}

/** Back arrow and title. */
@Composable
fun ScreenHeader(title: String, onBack: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onBack) { Icon(painterResource(R.drawable.ic_back), stringResource(R.string.back)) }
        Text(title, Modifier.padding(start = 4.dp).semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
    }
}

@Composable
fun Panel(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val shape = MaterialTheme.shapes.large
    Column(
        modifier.fillMaxWidth().clip(shape).background(palette.surface).border(1.dp, palette.line, shape),
        content = content,
    )
}

class Option<T>(val value: T, val label: String, val help: String? = null, val enabled: Boolean = true)

@Composable
fun <T> RadioList(options: List<Option<T>>, selected: T, onSelect: (T) -> Unit, modifier: Modifier = Modifier) {
    Column(modifier.fillMaxWidth().selectableGroup()) {
        options.forEach { option ->
            Row(
                Modifier.fillMaxWidth()
                    .selectable(option.value == selected, option.enabled, Role.RadioButton) { onSelect(option.value) }
                    .heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 10.dp),
                Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
            ) {
                RadioMark(option.value == selected, option.enabled)
                Column {
                    val colour = if (option.enabled) palette.text else palette.textMuted
                    Text(option.label, color = colour, style = MaterialTheme.typography.titleSmall)
                    if (option.help != null) Text(option.help, color = palette.textMuted, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}

/** Accent fill, dark dot and a border that also shows on light backgrounds, like the switches on Windows. */
@Composable
private fun RadioMark(selected: Boolean, enabled: Boolean) {
    val colours = palette
    Canvas(Modifier.size(24.dp).alpha(if (enabled) 1f else 0.5f)) {
        val stroke = 2.dp.toPx()
        val radius = (size.minDimension - stroke) / 2
        if (selected) {
            drawCircle(colours.accent, radius)
            drawCircle(colours.accentText, 5.dp.toPx())
        }
        drawCircle(if (selected) colours.accentInk else colours.lineStrong, radius, style = Stroke(stroke))
    }
}

/** A problem in plain words, with what to do about it. */
@Composable
fun Notice(
    @DrawableRes icon: Int,
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    actions: @Composable ColumnScope.() -> Unit,
) {
    val shape = RoundedCornerShape(28.dp)
    Column(
        modifier.fillMaxWidth().clip(shape).background(palette.surface).border(1.dp, palette.line, shape).padding(24.dp),
        Arrangement.spacedBy(12.dp),
    ) {
        Icon(painterResource(icon), null, Modifier.size(40.dp), tint = palette.warn)
        Text(title, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
        Text(body, Modifier.widthIn(max = 520.dp).padding(bottom = 8.dp), style = MaterialTheme.typography.bodyLarge)
        actions()
    }
}
