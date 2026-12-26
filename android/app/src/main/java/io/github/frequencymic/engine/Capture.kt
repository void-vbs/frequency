package io.github.frequencymic.engine

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.AudioEffect
import android.media.audiofx.AutomaticGainControl
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import android.os.Process
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Reads the microphone on its own thread, 10 ms at a time, straight into the native sender. */
internal class Capture(
    private val mode: () -> MicMode,
    private val onFrame: (ByteBuffer) -> Unit,
    /** Null when the microphone works again. */
    private val onProblem: (EngineError?) -> Unit,
) {
    @Volatile
    private var stopped = false

    @Volatile
    private var reopen = false

    private val thread = Thread(::run, "frequency-mic")

    fun start() = thread.start()

    /** Uses the new mode from the next frame on. */
    fun reopen() {
        reopen = true
    }

    fun stop() {
        stopped = true
        thread.join(1000)
    }

    private fun run() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
        val frame = ByteBuffer.allocateDirect(FRAME_BYTES).order(ByteOrder.nativeOrder())
        var failures = 0
        while (!stopped) {
            reopen = false
            val error = record(frame) { failures = 0 }
            if (stopped || error == null) continue
            // Another app may hold the microphone for a moment.
            failures++
            if (failures >= 3 || error == EngineError.MicDenied) onProblem(error)
            repeat(10) { if (!stopped) Thread.sleep(50) }
        }
    }

    /** Returns when stopped or reopened (null), or because of an error. */
    @SuppressLint("MissingPermission") // Checked before starting; a revocation is caught below.
    private fun record(frame: ByteBuffer, onWorking: () -> Unit): EngineError? {
        val mode = mode()
        val source = when (mode) {
            MicMode.Natural -> MediaRecorder.AudioSource.MIC
            MicMode.Voice -> MediaRecorder.AudioSource.VOICE_RECOGNITION
            MicMode.Raw -> MediaRecorder.AudioSource.UNPROCESSED
        }
        val minimum = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val record = try {
            AudioRecord.Builder()
                .setAudioSource(source)
                .setAudioFormat(
                    AudioFormat.Builder()
                        .setSampleRate(RATE)
                        .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .build(),
                )
                // Room for 80 ms, so a busy phone loses nothing. It does not add delay.
                .setBufferSizeInBytes(maxOf(minimum, FRAME_BYTES * 8))
                .build()
        } catch (_: SecurityException) {
            return EngineError.MicDenied
        } catch (_: UnsupportedOperationException) {
            return EngineError.MicBusy
        } catch (_: IllegalArgumentException) {
            return EngineError.Internal
        }
        val effects = if (mode == MicMode.Voice) emptyList() else disableEffects(record.audioSessionId)
        try {
            record.startRecording()
            if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) return EngineError.MicBusy
            var silenced = false
            var count = 0
            while (!stopped && !reopen) {
                val read = record.read(frame, FRAME_BYTES, AudioRecord.READ_BLOCKING)
                if (stopped) return null
                if (read != FRAME_BYTES) return EngineError.MicBusy
                onFrame(frame)
                // Once a second: a call or another app may be getting the sound instead.
                if (count++ % 100 == 0) {
                    onWorking()
                    val now = isSilenced(record)
                    if (count == 1 || now != silenced) onProblem(if (now) EngineError.MicBusy else null)
                    silenced = now
                }
            }
            return null
        } catch (_: IllegalStateException) {
            return EngineError.MicBusy
        } catch (_: SecurityException) {
            return EngineError.MicDenied
        } finally {
            effects.forEach(AudioEffect::release)
            try {
                record.stop()
            } catch (_: IllegalStateException) {
                // It never started.
            }
            record.release()
        }
    }

    private fun isSilenced(record: AudioRecord) =
        Build.VERSION.SDK_INT >= 29 && record.activeRecordingConfiguration?.isClientSilenced == true

    /** Some phones turn these on by themselves; the PC does its own processing. */
    private fun disableEffects(session: Int): List<AudioEffect> = listOfNotNull(
        effect { if (AutomaticGainControl.isAvailable()) AutomaticGainControl.create(session) else null },
        effect { if (NoiseSuppressor.isAvailable()) NoiseSuppressor.create(session) else null },
        effect { if (AcousticEchoCanceler.isAvailable()) AcousticEchoCanceler.create(session) else null },
    ).onEach {
        try {
            it.enabled = false
        } catch (_: IllegalStateException) {
            // Another app controls it.
        }
    }

    private fun effect(create: () -> AudioEffect?): AudioEffect? = try {
        create()
    } catch (_: RuntimeException) {
        // Manufacturers' effects fail in many ways, and none should stop the microphone.
        null
    }

    private companion object {
        const val RATE = 48_000
        const val FRAME_BYTES = 480 * 2
    }
}
