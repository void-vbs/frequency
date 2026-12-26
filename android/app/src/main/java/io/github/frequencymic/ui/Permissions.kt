package io.github.frequencymic.ui

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

enum class Access { Granted, NotAsked, Denied, Blocked }

@Stable
class PermissionState(private val ask: () -> Unit, private val current: () -> Access) {
    val access get() = current()
    val granted get() = access == Access.Granted
    fun request() = ask()
}

/**
 * [extra] permissions travel in the same request, but a "no" to them changes nothing.
 * [onResult] says whether [permission] was granted.
 */
@Composable
fun rememberPermission(permission: String, extra: List<String> = emptyList(), onResult: (Boolean) -> Unit): PermissionState {
    if (LocalInspectionMode.current) return remember { PermissionState({}, { Access.Granted }) }
    val context = LocalContext.current
    var access by rememberSaveable(permission) {
        mutableStateOf(if (context.has(permission)) Access.Granted else Access.NotAsked)
    }
    val result by rememberUpdatedState(onResult)
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        val granted = context.has(permission)
        val canAskAgain = context.activity()?.let { ActivityCompat.shouldShowRequestPermissionRationale(it, permission) } ?: false
        access = when {
            granted -> Access.Granted
            canAskAgain -> Access.Denied
            else -> Access.Blocked
        }
        result(granted)
    }
    // The user may come back from the Android settings with a different answer.
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        val has = context.has(permission)
        if (has) access = Access.Granted else if (access == Access.Granted) access = Access.NotAsked
    }
    return remember(permission) {
        PermissionState({ launcher.launch((listOf(permission) + extra).toTypedArray()) }, { access })
    }
}

fun Context.has(permission: String) =
    ContextCompat.checkSelfPermission(this, permission) == PackageManager.PERMISSION_GRANTED

private tailrec fun Context.activity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.activity()
    else -> null
}

fun Context.openAppSettings() =
    open(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))

fun Context.openWifiSettings() = open(Intent(Settings.ACTION_WIFI_SETTINGS))

fun Context.openUrl(url: String) = open(Intent(Intent.ACTION_VIEW, Uri.parse(url)))

private fun Context.open(intent: Intent) {
    try {
        startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        // Some devices have no browser or no settings screen. There is nothing else to offer.
    }
}
