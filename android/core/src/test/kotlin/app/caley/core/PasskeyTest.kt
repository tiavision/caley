package app.caley.core

import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import org.junit.jupiter.api.condition.EnabledIfEnvironmentVariable
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

/** Keys that are no phone's. */
private class SoftKeys : PasskeyKeys {
    private val all = HashMap<String, KeyPair>()
    private var n = 0
    override fun make(id: String) = KeyPairGenerator.getInstance("EC").run { initialize(ECGenParameterSpec("secp256r1")); generateKeyPair() }.also { all[id] = it }.public as ECPublicKey
    override fun has(id: String) = id in all
    override fun sign(id: String, data: ByteArray): ByteArray = Signature.getInstance("SHA256withECDSA").run { initSign(all[id]!!.private); update(data); sign() }
    override fun mac(id: String, data: ByteArray): ByteArray = Mac.getInstance("HmacSHA256").run { init(SecretKeySpec(id.encodeToByteArray(), "HmacSHA256")); doFinal(data) }
    override fun count(id: String) = ++n
    override fun remove(id: String) { all.remove(id) }
}

class PasskeyTest {
    @Test fun `only the server signed in to has its passkeys used`() {
        val keys = SoftKeys()
        val passkey = Passkey(keys, "https://caley.example.org")
        val r = PasskeyRequest("example.org", "AAAA", algorithms = listOf(-7), prf = "AAAA")
        val made = json.parseToJsonElement(passkey.create(r)).jsonObject
        val id = made["id"]!!.jsonPrimitive.content
        assertEquals(made["prf"], json.parseToJsonElement(passkey.get(r.copy(allow = listOf("other", id)), "u")).jsonObject["prf"])
        for (other in listOf("evil.example", "org", "ley.example.org", "x.caley.example.org")) assertEquals("SecurityError", assertFailsWith<PasskeyError> { passkey.create(r.copy(rpId = other)) }.name)
        assertEquals("SecurityError", assertFailsWith<PasskeyError> { Passkey(keys, "http://caley.example.org").get(r.copy(allow = listOf(id)), null) }.name)
        assertEquals("InvalidStateError", assertFailsWith<PasskeyError> { passkey.create(r.copy(exclude = listOf(id))) }.name)
        assertEquals("NotAllowedError", assertFailsWith<PasskeyError> { passkey.get(r.copy(allow = listOf("other")), null) }.name)
    }

    /** What Caley's server (webauthn-rs) makes of it: `CALEY_TEST_URL`, as LiveTest. */
    @Test @EnabledIfEnvironmentVariable(named = "CALEY_TEST_URL", matches = ".+")
    fun `the server takes a passkey made here, and its signature`(): Unit = runBlocking {
        val client = Client(MemoryVault(Tokens(System.getenv("CALEY_TEST_URL"), demo = true)))
        val passkey = Passkey(SoftKeys(), client.server)
        suspend fun post(path: String, body: JsonObject? = null) = json.parseToJsonElement(client.send("POST", client.url(path), body)).jsonObject
        fun JsonObject.text(key: String) = this[key]!!.jsonPrimitive.content

        val options = post("/api/webauthn/register/start")["publicKey"]!!.jsonObject
        val made = json.parseToJsonElement(passkey.create(PasskeyRequest(
            options["rp"]!!.jsonObject.text("id"), options.text("challenge"), options["user"]!!.jsonObject.text("id"),
            options["pubKeyCredParams"]!!.jsonArray.map { it.jsonObject["alg"]!!.jsonPrimitive.int },
        ))).jsonObject
        val id = post("/api/webauthn/register/finish", buildJsonObject {
            putJsonObject("credential") {
                put("id", made.text("id")); put("rawId", made.text("id")); put("type", "public-key")
                putJsonObject("response") { put("clientDataJSON", made.text("clientData")); put("attestationObject", made.text("attestation")) }
                putJsonObject("extensions") {}
            }
            put("device_label", "Test"); put("has_prf", true)
        }).text("cred_id")
        val asked = post("/api/webauthn/authenticate/start", buildJsonObject { put("prf_salt", "AAAA"); put("credential_id", id) })["publicKey"]!!.jsonObject
        val got = json.parseToJsonElement(passkey.get(PasskeyRequest(asked.text("rpId"), asked.text("challenge"), allow = asked["allowCredentials"]!!.jsonArray.map { it.jsonObject.text("id") }), null)).jsonObject
        assertEquals(id, post("/api/webauthn/authenticate/finish", buildJsonObject {
            put("id", id); put("rawId", id); put("type", "public-key"); putJsonObject("extensions") {}
            putJsonObject("response") { put("clientDataJSON", got.text("clientData")); put("authenticatorData", got.text("authenticatorData")); put("signature", got.text("signature")) }
        }).text("cred_id"))
        client.send("DELETE", client.url("/api/webauthn/credential"), buildJsonObject { put("cred_id", id) })
    }
}
