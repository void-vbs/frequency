package io.github.frequencymic.engine

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import io.github.frequencymic.R
import java.net.NetworkInterface
import java.net.SocketException
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import kotlinx.coroutines.flow.update
import org.json.JSONObject

/** Owns the connection and the microphone while in use, with the screen on or off. */
class MicService : Service() {
    private lateinit var engine: Engine
    private val main = Handler(Looper.getMainLooper())

    /** Starting and stopping wait for threads, so they happen here and in order. */
    private val worker: ExecutorService = Executors.newSingleThreadExecutor()
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLocks: List<WifiManager.WifiLock> = emptyList()

    @Volatile
    private var session: Session? = null
    private var shown: List<Any?>? = null

    /** In dBm. Android tells it with the network's other properties, without a scan. */
    @Volatile
    private var signal = UNKNOWN_SIGNAL
    private var lastStart = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        engine = EngineProvider.engine(this)
        running = this
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.engine_channel), NotificationManager.IMPORTANCE_LOW)
                .apply { setShowBadge(false) },
        )
        val networks = NetworkRequest.Builder()
            // Also networks without internet: the computer is all we need.
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
            .build()
        getSystemService(ConnectivityManager::class.java).registerNetworkCallback(networks, networkCallback)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStart = startId
        when (intent?.action) {
            MUTE -> if (engine.goal == null) stopSelf(startId) else setMuted(!engine.state.value.muted)
            STOP -> engine.disconnect()
            else -> begin()
        }
        return START_NOT_STICKY
    }

    private fun begin() {
        try {
            shown = null
            val type = if (Build.VERSION.SDK_INT >= 30) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0
            ServiceCompat.startForeground(this, NOTIFICATION, notification(), type)
        } catch (_: SecurityException) {
            engine.fail(EngineError.MicDenied)
            return stopSelf()
        } catch (_: IllegalStateException) {
            engine.fail(EngineError.Internal)
            return stopSelf()
        }
        val goal = engine.goal ?: return finish()
        holdLocks()
        work {
            session?.close()
            session = null
            if (engine.goal !== goal) return@work
            if (!hasLocalNetwork()) return@work end(EngineError.NoWifi)
            val identity = engine.store.identity() ?: return@work end(EngineError.Internal)
            val handle = when (goal) {
                is Goal.Pair -> NativeBridge.start(identity, phoneName(), false, goal.code, null, null)
                is Goal.Known ->
                    NativeBridge.start(identity, phoneName(), false, null, goal.pc.key, goal.pc.address)
            }
            identity.fill(0)
            if (handle == 0L) return@work end(EngineError.Internal)
            session = Session(handle, goal).also(Session::start)
        }
    }

    fun setMuted(muted: Boolean) {
        session?.let { NativeBridge.setMuted(it.handle, muted) }
    }

    fun micModeChanged() {
        session?.capture?.reopen()
    }

    /** Closes everything. The state is already up to date. */
    fun finish() {
        work {
            session?.close()
            session = null
            main.post {
                // Unless something new was started meanwhile.
                if (engine.goal == null) {
                    ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
                    // A start still on its way must arrive, or Android ends the app.
                    stopSelf(lastStart)
                }
            }
        }
    }

    private fun end(error: EngineError) {
        engine.fail(error)
        finish()
    }

    private fun work(task: () -> Unit) {
        try {
            worker.execute(task)
        } catch (_: RejectedExecutionException) {
            // The service is already gone.
        }
    }

    override fun onDestroy() {
        running = null
        val connectivity = getSystemService(ConnectivityManager::class.java)
        connectivity.unregisterNetworkCallback(networkCallback)
        connectivity.bindProcessToNetwork(null)
        work {
            session?.close()
            session = null
        }
        worker.shutdown()
        wifiLocks.filter { it.isHeld }.forEach { it.release() }
        wakeLock?.takeIf { it.isHeld }?.release()
        super.onDestroy()
    }

    /** One connection: the native sender, the microphone and the thread that listens to both. */
    private inner class Session(val handle: Long, private val goal: Goal) {
        val capture = Capture({ engine.state.value.micMode }, ::onFrame, ::onMicProblem)
        private val events = Thread(::listen, "frequency-events")

        @Volatile
        private var closed = false

        @Volatile
        private var connected = false

        /** False once closing, or when the user already asked for something else. */
        private val current get() = !closed && engine.goal === goal
        private var loudest = SILENCE
        private var frames = 0

        fun start() {
            events.start()
            capture.start()
        }

        fun close() {
            closed = true
            // First, so the computer hears the goodbye before anything else.
            NativeBridge.stop(handle)
            capture.stop()
            if (Thread.currentThread() !== events) events.join(1000)
            engine.connectedId = null
            engine.level.value = 0f
        }

        private fun onFrame(frame: java.nio.ByteBuffer) {
            loudest = maxOf(loudest, NativeBridge.pushFrame(handle, frame))
            // 33 times a second is enough for the eye.
            if (++frames < 3) return
            engine.level.value = if (connected && current) ((loudest + RANGE) / RANGE).coerceIn(0f, 1f) else 0f
            loudest = SILENCE
            frames = 0
        }

        private fun onMicProblem(error: EngineError?) {
            if (!current) return
            if (error == EngineError.MicDenied) return end(error)
            engine.state.update { it.copy(error = error) }
        }

        private fun listen() {
            var nextBattery = 0L
            while (!closed) {
                val now = System.currentTimeMillis()
                if (now >= nextBattery) {
                    nextBattery = now + 30_000
                    val battery = getSystemService(BatteryManager::class.java)
                        .getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
                    NativeBridge.setBattery(handle, battery)
                }
                val event = NativeBridge.nextEvent(handle, 500)
                if (!current) return
                if (event != null) handle(JSONObject(event))
                NativeBridge.setSignal(handle, signal)
                val rtt = NativeBridge.rttMs(handle).takeIf { it >= 0 && connected }
                val loss = NativeBridge.lossPct(handle).takeIf { it >= 0 && connected }
                val weak = signal != UNKNOWN_SIGNAL && signal < WEAK_SIGNAL
                engine.state.update { if (!current) it else it.copy(rttMs = rtt, lossPct = loss, weakSignal = weak) }
                if (current) updateNotification()
            }
        }

        private fun handle(event: JSONObject) {
            when (event.getString("type")) {
                "connected" -> {
                    connected = true
                    val pc = SavedPc(
                        event.getString("id"),
                        event.getString("name"),
                        event.getString("key"),
                        event.getString("address"),
                        System.currentTimeMillis(),
                    )
                    engine.connectedId = pc.id
                    engine.savePcs(listOf(pc) + engine.store.pcs.filter { it.id != pc.id })
                    engine.state.update { it.copy(status = ConnStatus.Connected, pcName = pc.name) }
                }
                "reconnecting" -> {
                    connected = false
                    engine.state.update { it.copy(status = ConnStatus.Reconnecting) }
                }
                "muted" -> engine.state.update { it.copy(muted = event.getBoolean("muted")) }
                "ended" -> {
                    connected = false
                    when (event.getString("reason")) {
                        "by_pc" -> engine.disconnect()
                        "forgotten" -> engine.connectedId?.let(engine::forget) ?: engine.disconnect()
                        "pairing_expired" -> end(EngineError.PairingExpired)
                        "pairing_failed" -> end(EngineError.PairingFailed)
                        else -> end(EngineError.Internal)
                    }
                }
            }
        }
    }

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        private var used: Network? = null

        override fun onAvailable(network: Network) = use(network)

        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            if (Build.VERSION.SDK_INT >= 29 && network == used) signal = capabilities.signalStrength
        }

        /** When changing networks, the old one is lost after the new one is in use. */
        override fun onLost(network: Network) {
            if (network == used) use(null)
        }

        /** Wi-Fi even when Android prefers mobile data, as it does without internet. */
        private fun use(network: Network?) {
            used = network
            signal = UNKNOWN_SIGNAL
            getSystemService(ConnectivityManager::class.java).bindProcessToNetwork(network)
            session?.let { NativeBridge.networkChanged(it.handle) }
        }
    }

    /** Wi-Fi, cable, or the phone's own hotspot. Mobile data does not count. */
    private fun hasLocalNetwork(): Boolean = try {
        NetworkInterface.getNetworkInterfaces()?.asSequence().orEmpty().any { network ->
            network.isUp && LOCAL.any(network.name::startsWith) &&
                network.inetAddresses.asSequence().any { it is java.net.Inet4Address }
        }
    } catch (_: SocketException) {
        true
    }

    /**
     * The low latency lock only works with the app on screen. The other one also works with the
     * screen off, but from Android 14 on it may count as a low latency one. Then what keeps Wi-Fi
     * awake is the sound itself, a packet every 10 ms.
     */
    @Suppress("DEPRECATION")
    private fun holdLocks() {
        if (wakeLock != null) return
        wakeLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "frequency:mic")
            .apply {
                setReferenceCounted(false)
                acquire()
            }
        val wifi = applicationContext.getSystemService(WifiManager::class.java)
        val modes = listOfNotNull(
            WifiManager.WIFI_MODE_FULL_HIGH_PERF,
            if (Build.VERSION.SDK_INT >= 29) WifiManager.WIFI_MODE_FULL_LOW_LATENCY else null,
        )
        wifiLocks = modes.map { mode ->
            wifi.createWifiLock(mode, "frequency:mic:$mode").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
    }

    private fun phoneName(): String = Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)
        ?.takeIf(String::isNotBlank) ?: Build.MODEL

    private fun updateNotification() {
        val state = engine.state.value
        val now = listOf(state.status, state.muted, state.pcName)
        if (now == shown || state.status == ConnStatus.Idle || state.status == ConnStatus.Error) return
        shown = now
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION, notification())
    }

    private fun notification(): Notification {
        val state = engine.state.value
        val name = state.pcName.orEmpty()
        val title = when {
            state.status == ConnStatus.Reconnecting -> getString(R.string.engine_reconnecting, name)
            state.status != ConnStatus.Connected -> getString(R.string.engine_connecting)
            state.muted -> getString(R.string.engine_muted, name)
            else -> getString(R.string.engine_connected, name)
        }
        val open = packageManager.getLaunchIntentForPackage(packageName)?.let {
            PendingIntent.getActivity(this, 0, it, PendingIntent.FLAG_IMMUTABLE)
        }
        val mute = getString(if (state.muted) R.string.engine_unmute else R.string.engine_mute)
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_mic)
            .setContentTitle(title)
            .setContentIntent(open)
            .setOngoing(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(if (state.muted) R.drawable.ic_mic else R.drawable.ic_mic_off, mute, action(MUTE))
            .addAction(R.drawable.ic_stop, getString(R.string.engine_stop), action(STOP))
            .build()
    }

    private fun action(name: String): PendingIntent =
        PendingIntent.getService(this, 0, intent(this, name), PendingIntent.FLAG_IMMUTABLE)

    internal companion object {
        const val START = "io.github.frequencymic.START"
        private const val MUTE = "io.github.frequencymic.MUTE"
        private const val STOP = "io.github.frequencymic.STOP"
        private const val CHANNEL = "mic"
        private const val NOTIFICATION = 1

        /** Bottom of the meter, in dBFS. */
        private const val RANGE = 54f
        private const val SILENCE = -100f

        /** Same as NetworkCapabilities.SIGNAL_STRENGTH_UNSPECIFIED, which is newer than our oldest Android. */
        private const val UNKNOWN_SIGNAL = Int.MIN_VALUE

        /** The same limit as in the computer's app. */
        private const val WEAK_SIGNAL = -72
        private val LOCAL = listOf("wlan", "swlan", "ap", "softap", "eth", "rndis", "usb", "bt-pan", "ncm")

        /** Both run in the same process. */
        @Volatile
        var running: MicService? = null
            private set

        fun intent(context: Context, action: String): Intent =
            Intent(context, MicService::class.java).setAction(action)
    }
}
