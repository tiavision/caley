package app.caley

import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.hardware.biometrics.BiometricManager.Authenticators.BIOMETRIC_STRONG
import android.hardware.biometrics.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import androidx.annotation.RequiresApi
import androidx.core.content.edit
import app.caley.core.PasskeyError
import app.caley.core.PasskeyKeys
import kotlinx.coroutines.suspendCancellableCoroutine
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import javax.crypto.KeyGenerator
import javax.crypto.Mac
import javax.crypto.SecretKey
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/**
 * The phone's passkeys, for the vault only: two keys each in the Android Keystore (StrongBox where the phone has one), which
 * never leave it and work for [SECONDS] after the screen lock was passed in [confirm]'s prompt. As native/'s Authenticator.kt.
 * Android 11 and later: a prompt that takes the phone's PIN, keys that last for a time.
 */
@RequiresApi(Build.VERSION_CODES.R)
class PasskeyStore(private val context: Context) : PasskeyKeys {
    private val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
    private val prefs = context.getSharedPreferences("passkeys", Context.MODE_PRIVATE)

    override fun make(id: String): ECPublicKey {
        fun <T> best(make: (Boolean) -> T): T = try { make(true) } catch (_: StrongBoxUnavailableException) { make(false) }
        val pair = best { strong ->
            KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, KEYSTORE).run {
                initialize(KeyGenParameterSpec.Builder(alias(id, SIGN), KeyProperties.PURPOSE_SIGN).setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1")).setDigests(KeyProperties.DIGEST_SHA256).locked(strong))
                generateKeyPair()
            }
        }
        best { strong ->
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_HMAC_SHA256, KEYSTORE).run {
                init(KeyGenParameterSpec.Builder(alias(id, PRF), KeyProperties.PURPOSE_SIGN).locked(strong))
                generateKey()
            }
        }
        return pair.public as ECPublicKey
    }

    private fun KeyGenParameterSpec.Builder.locked(strongBox: Boolean) = apply {
        setUserAuthenticationRequired(true)
        setUserAuthenticationParameters(SECONDS, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
        // (another finger added needs the PIN; it must not cost the vault)
        setInvalidatedByBiometricEnrollment(false)
        if (strongBox) setIsStrongBoxBacked(true)
    }.build()

    override fun has(id: String) = store.containsAlias(alias(id, SIGN)) && store.containsAlias(alias(id, PRF))
    override fun sign(id: String, data: ByteArray): ByteArray = Signature.getInstance("SHA256withECDSA").run { initSign(store.getKey(alias(id, SIGN), null) as PrivateKey); update(data); sign() }
    override fun mac(id: String, data: ByteArray): ByteArray = Mac.getInstance("HmacSHA256").run { init(store.getKey(alias(id, PRF), null) as SecretKey); doFinal(data) }
    override fun count(id: String) = (prefs.getInt("count:$id", 0) + 1).also { prefs.edit(commit = true) { putInt("count:$id", it) } }
    override fun remove(id: String) {
        for (use in listOf(SIGN, PRF)) runCatching { store.deleteEntry(alias(id, use)) }
        prefs.edit { remove("count:$id"); remove("user:$id") }
    }

    fun user(id: String) = prefs.getString("user:$id", null)
    fun setUser(id: String, user: String?) = prefs.edit(commit = true) { putString("user:$id", user) }

    fun clear() { for (a in store.aliases().toList()) if (a.startsWith(PREFIX)) runCatching { store.deleteEntry(a) }; prefs.edit { clear() } }

    /** Asks for the finger, the face or the PIN (on the main thread). */
    suspend fun confirm(activity: Activity): Unit = suspendCancellableCoroutine { done ->
        val stop = CancellationSignal()
        done.invokeOnCancellation { stop.cancel() }
        BiometricPrompt.Builder(activity).setTitle(activity.getString(R.string.vault_unlock)).setDescription(activity.getString(R.string.vault_unlock_text))
            .setAllowedAuthenticators(BIOMETRIC_STRONG or DEVICE_CREDENTIAL).build()
            .authenticate(stop, activity.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) { if (done.isActive) done.resume(Unit) }
                override fun onAuthenticationError(code: Int, message: CharSequence) { if (done.isActive) done.resumeWithException(PasskeyError("NotAllowedError", "$message")) }
            })
    }

    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val PREFIX = "caley-passkey-"
        private const val SIGN = "sign"
        private const val PRF = "prf"
        private const val SECONDS = 10
        private fun alias(id: String, use: String) = "$PREFIX$id-$use"

        /** a lock on the phone's screen: without one there is nothing to keep the keys with */
        fun locks(context: Context) = context.getSystemService(KeyguardManager::class.java).isDeviceSecure
    }
}
