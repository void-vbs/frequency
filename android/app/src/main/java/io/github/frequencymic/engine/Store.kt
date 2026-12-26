package io.github.frequencymic.engine

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

internal data class SavedPc(
    val id: String,
    val name: String,
    val key: String,
    val address: String,
    val lastSeen: Long,
)

/** Paired computers, settings, and this phone's key encrypted with the Android Keystore. */
internal class Store(context: Context) {
    private val prefs = context.getSharedPreferences("frequency", Context.MODE_PRIVATE)

    var micMode: MicMode
        get() = MicMode.entries.find { it.name == prefs.getString("micMode", null) } ?: MicMode.Natural
        set(value) = prefs.edit { putString("micMode", value.name) }

    var pcs: List<SavedPc>
        get() = try {
            val list = JSONArray(prefs.getString("pcs", "[]"))
            List(list.length()) { i ->
                val pc = list.getJSONObject(i)
                SavedPc(
                    pc.getString("id"),
                    pc.getString("name"),
                    pc.getString("key"),
                    pc.getString("address"),
                    pc.getLong("lastSeen"),
                )
            }
        } catch (_: JSONException) {
            emptyList()
        }
        set(value) {
            val list = JSONArray()
            for (pc in value) {
                list.put(
                    JSONObject()
                        .put("id", pc.id)
                        .put("name", pc.name)
                        .put("key", pc.key)
                        .put("address", pc.address)
                        .put("lastSeen", pc.lastSeen),
                )
            }
            prefs.edit { putString("pcs", list.toString()) }
        }

    /** Creates the key the first time. Slow then, so not for the main thread. */
    @Synchronized
    fun identity(): ByteArray? {
        prefs.getString("identity", null)?.let { saved ->
            try {
                return decrypt(Base64.decode(saved, Base64.NO_WRAP))
            } catch (_: GeneralSecurityException) {
                // The Keystore was wiped. The computers only know the old key.
                pcs = emptyList()
            } catch (_: IllegalArgumentException) {
                pcs = emptyList()
            }
        }
        val fresh = NativeBridge.newIdentity() ?: return null
        return try {
            val sealed = Base64.encodeToString(encrypt(fresh), Base64.NO_WRAP)
            prefs.edit(commit = true) { putString("identity", sealed) }
            fresh
        } catch (_: GeneralSecurityException) {
            // Never store it in the clear. It works until the app is closed.
            fresh
        }
    }

    private fun encrypt(plain: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, storeKey())
        return cipher.iv + cipher.doFinal(plain)
    }

    private fun decrypt(sealed: ByteArray): ByteArray {
        if (sealed.size <= IV) throw GeneralSecurityException("too short")
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, storeKey(), GCMParameterSpec(128, sealed, 0, IV))
        return cipher.doFinal(sealed, IV, sealed.size - IV)
    }

    private fun storeKey(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply {
            try {
                load(null)
            } catch (e: java.io.IOException) {
                throw GeneralSecurityException(e)
            }
        }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val spec = KeyGenParameterSpec.Builder(
            ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        return try {
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
                .apply { init(spec) }
                .generateKey()
        } catch (e: java.security.ProviderException) {
            // Broken Keystores throw this unchecked.
            throw GeneralSecurityException(e)
        }
    }

    private companion object {
        const val ALIAS = "frequency-identity"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV = 12
    }
}
