package app.caley.core

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrl
import okio.ByteString.Companion.decodeBase64
import okio.ByteString.Companion.toByteString
import java.io.ByteArrayOutputStream
import java.math.BigInteger
import java.security.MessageDigest
import java.security.interfaces.ECPublicKey

/** The two keys of each of the phone's passkeys, which never leave where they are kept (on Android: app/…/PasskeyStore.kt). */
interface PasskeyKeys {
    /** new keys: one that signs (P-256), one for the PRF (HMAC-SHA256) */
    fun make(id: String): ECPublicKey
    fun has(id: String): Boolean
    fun sign(id: String, data: ByteArray): ByteArray
    fun mac(id: String, data: ByteArray): ByteArray
    /** how often it has signed, this time included */
    fun count(id: String): Int
    fun remove(id: String)
}

/** What a page asks of `navigator.credentials` (frontend/app-vault/src/bridge.ts); bytes in base64url. */
@Serializable data class PasskeyRequest(
    val rpId: String, val challenge: String, val userId: String? = null, val algorithms: List<Int> = emptyList(),
    val exclude: List<String> = emptyList(), val allow: List<String> = emptyList(), val prf: String? = null,
)

/** The page's `DOMException`. */
class PasskeyError(val name: String, message: String) : Exception(message)

/**
 * WebAuthn as Caley's vault uses it, for the server the app is signed in to: ES256, attestation "none", user present and
 * verified (the caller asks for the screen lock first), and the PRF extension as the spec derives it. What decides who may
 * ask, the origin, is the server's address, never what the page says.
 */
class Passkey(private val keys: PasskeyKeys, server: String) {
    private val home = server.toHttpUrl()
    private val origin = "${home.scheme}://${home.host}" + if (home.port == okhttp3.HttpUrl.defaultPort(home.scheme)) "" else ":${home.port}"

    /** the passkey a request is for, before the person is asked for anything */
    fun check(kind: String, r: PasskeyRequest): String? {
        val secure = home.isHttps || home.host == "localhost"
        if (!secure || !(home.host == r.rpId || home.host.endsWith("." + r.rpId) && '.' in r.rpId)) throw PasskeyError("SecurityError", "${r.rpId} is not allowed for ${home.host}")
        if (kind == "create") {
            if (r.algorithms.isNotEmpty() && ES256 !in r.algorithms) throw PasskeyError("NotSupportedError", "only ES256")
            if (r.exclude.any(keys::has)) throw PasskeyError("InvalidStateError", "already registered on this device")
            return null
        }
        return r.allow.firstOrNull(keys::has) ?: throw PasskeyError("NotAllowedError", "no passkey for it on this phone")
    }

    fun create(r: PasskeyRequest): String {
        check("create", r)
        val id = ByteArray(32).also { java.security.SecureRandom().nextBytes(it) }
        val key = keys.make(b64(id))
        val cose = Cbor.map(
            Cbor.int(1) to Cbor.int(2), Cbor.int(3) to Cbor.int(ES256), Cbor.int(-1) to Cbor.int(1),
            Cbor.int(-2) to Cbor.bytes(coordinate(key.w.affineX)), Cbor.int(-3) to Cbor.bytes(coordinate(key.w.affineY)),
        )
        // (no AAGUID)
        val auth = authenticator(r.rpId, 0x45, 0) + ByteArray(16) + byteArrayOf((id.size ushr 8).toByte(), id.size.toByte()) + id + cose
        return buildJsonObject {
            put("id", b64(id))
            put("clientData", b64(clientData("webauthn.create", r.challenge)))
            put("attestation", b64(Cbor.map(Cbor.text("fmt") to Cbor.text("none"), Cbor.text("attStmt") to Cbor.map(), Cbor.text("authData") to Cbor.bytes(auth))))
            r.prf?.let { put("prf", prf(b64(id), it)) }
        }.toString()
    }

    /** @param user the user ID the passkey was made with */
    fun get(r: PasskeyRequest, user: String?): String {
        val id = check("get", r)!!
        val client = clientData("webauthn.get", r.challenge)
        val auth = authenticator(r.rpId, 0x05, keys.count(id))
        return buildJsonObject {
            put("id", id)
            put("clientData", b64(client))
            put("authenticatorData", b64(auth))
            put("signature", b64(keys.sign(id, auth + sha256(client))))
            user?.let { put("userHandle", it) }
            r.prf?.let { put("prf", prf(id, it)) }
        }.toString()
    }

    private fun prf(id: String, input: String) = b64(keys.mac(id, sha256("WebAuthn PRF".encodeToByteArray() + 0 + (input.decodeBase64() ?: throw PasskeyError("DataError", "prf")).toByteArray())))

    private fun clientData(type: String, challenge: String) =
        buildJsonObject { put("type", type); put("challenge", challenge); put("origin", origin); put("crossOrigin", false) }.toString().encodeToByteArray()

    private fun authenticator(rpId: String, flags: Int, count: Int) =
        sha256(rpId.encodeToByteArray()) + flags.toByte() + byteArrayOf((count ushr 24).toByte(), (count ushr 16).toByte(), (count ushr 8).toByte(), count.toByte())

    private fun coordinate(value: BigInteger): ByteArray = value.toByteArray().dropWhile { it == 0.toByte() }.toByteArray().let { ByteArray(32 - it.size) + it }

    private companion object {
        const val ES256 = -7
        fun sha256(b: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(b)
        fun b64(b: ByteArray) = b.toByteString().base64Url().trimEnd('=')
    }
}

/** The CBOR WebAuthn needs: integers, byte and text strings, maps (in the order given, the canonical one). */
private object Cbor {
    fun int(value: Int) = if (value >= 0) head(0, value) else head(1, -1 - value)
    fun bytes(value: ByteArray) = head(2, value.size) + value
    fun text(value: String) = value.encodeToByteArray().let { head(3, it.size) + it }
    fun map(vararg entries: Pair<ByteArray, ByteArray>): ByteArray = ByteArrayOutputStream().apply {
        write(head(5, entries.size))
        for ((k, v) in entries) { write(k); write(v) }
    }.toByteArray()

    private fun head(major: Int, n: Int): ByteArray {
        val type = major shl 5
        return when {
            n < 24 -> byteArrayOf((type or n).toByte())
            n < 0x100 -> byteArrayOf((type or 24).toByte(), n.toByte())
            else -> byteArrayOf((type or 25).toByte(), (n ushr 8).toByte(), n.toByte())
        }
    }
}
