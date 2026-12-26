package io.github.frequencymic

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import io.github.frequencymic.engine.EngineProvider
import io.github.frequencymic.ui.FrequencyApp

class MainActivity : ComponentActivity() {
    /** A pairing link opened from outside. The app asks before it does anything with it. */
    private var link by mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // After a rotation or from the recent apps list the intent is an old one.
        val old = intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (savedInstanceState == null && !old) readLink(intent)
        val engine = EngineProvider.get(applicationContext)
        setContent { FrequencyApp(engine, link, onLinkHandled = { link = null }) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        readLink(intent)
    }

    private fun readLink(intent: Intent) {
        if (intent.action == Intent.ACTION_VIEW) link = intent.dataString
    }
}
