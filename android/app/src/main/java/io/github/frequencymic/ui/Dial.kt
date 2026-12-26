package io.github.frequencymic.ui

import android.provider.Settings
import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlinx.coroutines.flow.StateFlow

enum class DialMode { Resting, Searching, Live, Muted }

private const val STEP_MS = 33L
private const val FALL_PER_STEP = STEP_MS / 180f
private const val CLIP_STEPS = 18 // 600 ms
private const val LOCK_MS = 700f
private const val HISTORY = 256

/** True when the user turned animations off in Android. */
@Composable
fun rememberReducedMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
}

/** What the dial remembers between frames. Plain fields: only [frame] makes it draw again. */
private class DialModel {
    var frame by mutableIntStateOf(0)
    val levels = FloatArray(HISTORY)
    var level = 0f
    var needle = 0f // offset from the centre, -1..1
    var phase = 0f
    var lockFrom = 0f
    var lockAt = 0L

    /** Moves on one step. Returns false when nothing will change until the mode or the level does. */
    fun step(now: Long, elapsed: Long, mode: DialMode, target: Float, still: Boolean): Boolean {
        if (mode == DialMode.Searching) {
            levels.fill(0f)
            level = 0f
            lockAt = 0
            phase += elapsed / 1600f
            needle = if (still) 0f else sin(phase * PI.toFloat()) * 0.33f
            return !still
        }
        if (needle != 0f && lockAt == 0L) {
            lockAt = now
            lockFrom = needle
        }
        if (lockAt != 0L) {
            // Overshoots a little, like a needle that finds its station.
            val t = (now - lockAt) / LOCK_MS
            needle = if (t >= 1f || still) 0f else lockFrom * exp(-6f * t) * cos(9f * t)
            if (needle == 0f) lockAt = 0
        }
        if (mode == DialMode.Live) {
            level = max(target, level - FALL_PER_STEP)
            levels.copyInto(levels, 1, 0, HISTORY - 1)
            levels[0] = level
            return true
        }
        level = 0f
        var moving = needle != 0f
        for (i in levels.indices) {
            levels[i] = max(0f, levels[i] - FALL_PER_STEP)
            if (levels[i] > 0f) moving = true
        }
        return moving
    }
}

/**
 * The live wave as a radio dial. Geometry, timing and colours come from design/BRAND.md.
 * Decorative: the screen says the same in words. [knobRadius] is the space under the mute button.
 */
@Composable
fun Dial(level: StateFlow<Float>, mode: DialMode, knobRadius: Dp, modifier: Modifier = Modifier) {
    val model = remember { DialModel() }
    val still = rememberReducedMotion()
    val colours = palette

    // The frame clock stops by itself when the app is not visible.
    LaunchedEffect(mode, still, level) {
        var last = 0L
        var moving = true
        while (moving) {
            withFrameMillis { now ->
                val elapsed = if (last == 0L) STEP_MS else now - last
                if (elapsed >= STEP_MS - 4) {
                    last = now
                    moving = model.step(now, min(elapsed, STEP_MS * 3), mode, level.value, still)
                    model.frame++
                }
            }
        }
    }
    Canvas(modifier) {
        model.frame // read here, so a new frame only draws and never recomposes
        drawDial(model, mode, colours, knobRadius.toPx(), still)
    }
}

private fun DrawScope.drawDial(model: DialModel, mode: DialMode, colours: Palette, knob: Float, still: Boolean) {
    val pitch = 9.dp.toPx()
    val stroke = 3.dp.toPx()
    val rest = 8.dp.toPx()
    val restTall = 16.dp.toPx()
    val centre = size.width / 2
    val middle = size.height / 2
    val count = ceil(centre / pitch).toInt()
    val hidden = ceil(knob / pitch).toInt()
    val steps = (count - hidden + 1).coerceAtLeast(1)
    val needleX = centre + model.needle * (centre - 12.dp.toPx())

    fun line(x: Float, height: Float, width: Float, colour: Color) {
        val half = max(0f, (height - width) / 2)
        drawLine(colour, Offset(x, middle - half), Offset(x, middle + half), width, StrokeCap.Round)
    }

    for (i in -count..count) {
        val n = abs(i)
        if (n < hidden) continue
        val x = centre + i * pitch
        var height = if (n % 5 == 0) restTall else rest
        val step = n - hidden
        val level = model.levels[if (still) 0 else min(step, HISTORY - 1)]
        height += level * (1f - step / steps.toFloat()).coerceAtLeast(0f).pow(0.6f) * (size.height * 0.8f - restTall)
        val colour = when (mode) {
            DialMode.Muted -> colours.waveMuted
            DialMode.Live -> when {
                // Every other tick stays dark, so the red ones stand out.
                level >= CLIPPING_LEVEL && (still || step < CLIP_STEPS) -> if (step % 2 == 0) colours.waveClip else colours.wave1
                step < steps / 3f -> colours.wave1
                step < steps * 0.85f -> colours.wave2
                else -> colours.wave3
            }
            else -> {
                val near = abs(x - needleX) / pitch
                if (near < 2.5f) height += 12.dp.toPx() * (1 - near / 2.5f)
                colours.waveIdle
            }
        }
        line(x, height, stroke, colour)
    }
    val needle = when (mode) {
        DialMode.Live -> colours.wave1
        DialMode.Muted -> colours.waveMuted
        else -> colours.accentInk
    }
    line(needleX, size.height - 4.dp.toPx(), 4.dp.toPx(), needle)
}
