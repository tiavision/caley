package app.caley

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import app.caley.core.Pending
import app.caley.core.Tokens
import app.caley.core.Vault
import app.caley.core.json
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.serialization.encodeToString

/** The sign-in, encrypted with a key that never leaves the phone's Keystore. */
class Keys(context: Context) : Vault {
    private val prefs = context.getSharedPreferences("keys", Context.MODE_PRIVATE)

    override var tokens: Tokens? = read("tokens")?.let { runCatching { json.decodeFromString<Tokens>(it) }.getOrNull() }
        @Synchronized get
        @Synchronized set(value) { field = value; write("tokens", value?.let { json.encodeToString(it) }) }

    override var session: String? = read("session")
        @Synchronized get
        @Synchronized set(value) { if (field != value) { field = value; write("session", value) } }

    override var pending: Pending?
        get() = read("pending")?.let { runCatching { json.decodeFromString<Pending>(it) }.getOrNull() }
        set(value) = write("pending", value?.let { json.encodeToString(it) })

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build(),
            )
        }.generateKey()
    }

    override fun seal(text: String): String {
        val cipher = Cipher.getInstance(AES).apply { init(Cipher.ENCRYPT_MODE, key()) }
        return Base64.encodeToString(cipher.iv + cipher.doFinal(text.encodeToByteArray()), Base64.NO_WRAP)
    }

    // a key the phone no longer has (a restored backup, a cleared Keystore) opens nothing: a sign-in to make again
    override fun open(sealed: String): String? = runCatching {
        val bytes = Base64.decode(sealed, Base64.NO_WRAP)
        val cipher = Cipher.getInstance(AES).apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, 12)) }
        cipher.doFinal(bytes, 12, bytes.size - 12).decodeToString()
    }.getOrNull()

    private fun write(name: String, value: String?) = prefs.edit(commit = true) { if (value == null) remove(name) else putString(name, seal(value)) }

    private fun read(name: String): String? = prefs.getString(name, null)?.let(::open)

    private companion object {
        const val ALIAS = "caley"
        const val AES = "AES/GCM/NoPadding"
    }
}
