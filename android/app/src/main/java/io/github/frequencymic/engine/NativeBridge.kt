package io.github.frequencymic.engine

import java.nio.ByteBuffer

/** Functions of crates/frequency-android. Handles are plain numbers, and an old one is harmless. */
internal object NativeBridge {
    init {
        System.loadLibrary("frequency")
    }

    @JvmStatic external fun newIdentity(): ByteArray?
    @JvmStatic external fun codeName(text: String): String?

    @JvmStatic external fun start(
        identity: ByteArray,
        name: String,
        muted: Boolean,
        code: String?,
        key: String?,
        address: String?,
    ): Long

    /** `frame` is a direct buffer with 480 samples. Returns their peak in dBFS. */
    @JvmStatic external fun pushFrame(handle: Long, frame: ByteBuffer): Float
    @JvmStatic external fun nextEvent(handle: Long, timeoutMs: Int): String?
    @JvmStatic external fun setMuted(handle: Long, muted: Boolean)
    @JvmStatic external fun setBattery(handle: Long, percent: Int)
    /** Wi-Fi strength in dBm, or [Int.MIN_VALUE] when unknown. */
    @JvmStatic external fun setSignal(handle: Long, dbm: Int)
    @JvmStatic external fun networkChanged(handle: Long)
    @JvmStatic external fun rttMs(handle: Long): Int
    /** -1 when unknown. */
    @JvmStatic external fun lossPct(handle: Long): Float
    @JvmStatic external fun stop(handle: Long)
}
