package io.github.frequencymic.ui

import android.Manifest
import android.util.Size
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.lifecycle.awaitInstance
import androidx.camera.view.PreviewView
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import io.github.frequencymic.R
import java.util.concurrent.Executors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** [onCode] returns false when the code is not ours, and scanning goes on. */
@Composable
fun ScanScreen(onCode: (String) -> Boolean, onBack: () -> Unit) {
    val context = LocalContext.current
    val camera = rememberPermission(Manifest.permission.CAMERA) {}
    LaunchedEffect(Unit) { if (camera.access == Access.NotAsked) camera.request() }

    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        ScreenHeader(stringResource(R.string.scan_code), onBack)
        when (camera.access) {
            Access.Granted -> Scanner(onCode, Modifier.weight(1f))
            Access.NotAsked -> Unit // the system dialog is on top
            else -> Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                val blocked = camera.access == Access.Blocked
                Notice(
                    R.drawable.ic_qr, stringResource(R.string.scan_camera_title),
                    stringResource(if (blocked) R.string.scan_camera_blocked else R.string.scan_camera_body),
                ) {
                    if (blocked) MainButton(stringResource(R.string.open_settings), context::openAppSettings, Modifier.fillMaxWidth())
                    else MainButton(stringResource(R.string.scan_camera_allow), camera::request, Modifier.fillMaxWidth())
                }
            }
        }
    }
}

@Composable
private fun Scanner(onCode: (String) -> Boolean, modifier: Modifier) {
    var notOurs by remember { mutableStateOf(0) }
    var failed by remember { mutableStateOf(false) }
    val handle by rememberUpdatedState(onCode)
    LaunchedEffect(notOurs) {
        if (notOurs > 0) {
            delay(4000)
            notOurs = 0
        }
    }
    Column(modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
        Box(Modifier.weight(1f).fillMaxWidth().clip(MaterialTheme.shapes.extraLarge).background(palette.surfaceSunken), Alignment.Center) {
            if (failed) Text(stringResource(R.string.scan_camera_failed), Modifier.padding(24.dp).widthIn(max = 420.dp))
            else CameraView(onText = { if (!handle(it)) notOurs++ }, onFailed = { failed = true })
        }
        Column(Modifier.heightIn(min = 104.dp).padding(top = 16.dp).semantics { liveRegion = LiveRegionMode.Polite }) {
            Text(stringResource(if (notOurs > 0) R.string.scan_not_ours else R.string.scan_title), style = MaterialTheme.typography.titleLarge)
            Text(stringResource(R.string.scan_body), Modifier.padding(top = 4.dp), color = palette.textMuted, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
private fun CameraView(onText: (String) -> Unit, onFailed: () -> Unit) {
    if (LocalInspectionMode.current) return
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val view = remember { PreviewView(context).apply { implementationMode = PreviewView.ImplementationMode.COMPATIBLE } }
    val executor = remember { Executors.newSingleThreadExecutor() }
    val text by rememberUpdatedState(onText)
    DisposableEffect(Unit) { onDispose { executor.shutdown() } }
    LaunchedEffect(owner) {
        var provider: ProcessCameraProvider? = null
        val preview = Preview.Builder().build().apply { surfaceProvider = view.surfaceProvider }
        // The code holds a key and a token, so it is dense: 640x480 is not enough from a distance.
        val sizes = ResolutionSelector.Builder().setResolutionStrategy(
            ResolutionStrategy(Size(1280, 720), ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER),
        ).build()
        val analysis = ImageAnalysis.Builder().setResolutionSelector(sizes).build()
        try {
            provider = ProcessCameraProvider.awaitInstance(context)
            val reader = CodeReader()
            analysis.setAnalyzer(executor) { image ->
                val found = image.use(reader::read)
                if (found != null) view.post { text(found) }
            }
            val lens = if (provider.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)) CameraSelector.DEFAULT_BACK_CAMERA
            else CameraSelector.DEFAULT_FRONT_CAMERA
            provider.bindToLifecycle(owner, lens, preview, analysis)
            kotlinx.coroutines.awaitCancellation()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            onFailed()
        } finally {
            analysis.clearAnalyzer()
            provider?.unbind(preview, analysis)
        }
    }
    AndroidView({ view }, Modifier.fillMaxSize())
}

/** Finds a QR code in a camera frame. Repeats of the same text are reported once every 2 s. */
private class CodeReader {
    private val reader = QRCodeReader()
    private val hints = mapOf(DecodeHintType.TRY_HARDER to true, DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE))
    private var bytes = ByteArray(0)
    private var last = ""
    private var lastAt = 0L

    fun read(image: ImageProxy): String? {
        val plane = image.planes[0]
        val buffer = plane.buffer.apply { rewind() }
        // The last row may come without its padding.
        val needed = plane.rowStride * image.height
        if (bytes.size != needed) bytes = ByteArray(needed)
        buffer.get(bytes, 0, minOf(needed, buffer.remaining()))
        val source = PlanarYUVLuminanceSource(bytes, plane.rowStride, image.height, 0, 0, image.width, image.height, false)
        val text = try {
            reader.decode(BinaryBitmap(HybridBinarizer(source)), hints).text
        } catch (_: ReaderException) {
            return null
        } finally {
            reader.reset()
        }
        val now = System.nanoTime()
        if (text == last && now - lastAt < 2_000_000_000) return null
        last = text
        lastAt = now
        return text
    }
}
