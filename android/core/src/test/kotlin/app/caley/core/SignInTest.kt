package app.caley.core

import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.HttpUrl.Companion.toHttpUrl
import java.util.concurrent.atomic.AtomicInteger
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** A provider and a Caley behind a proxy in one server: the proxy wants a current token, Caley a session. */
class SignInTest {
    private val web = MockWebServer()
    private val home get() = web.url("/").toString().trimEnd('/')
    private val renewals = AtomicInteger()
    private var valid = "a0"
    private var renews = true
    private var session = 0
    private var proxyClosed = false
    /** Caley signs the app in itself: it is the issuer (backend/src/app_auth/own.rs) */
    private var own = false
    private var ended: String? = null

    init {
        web.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                fun answer(code: Int, body: String = "", vararg headers: Pair<String, String>) =
                    MockResponse.Builder().code(code).body(body).apply { headers.forEach { addHeader(it.first, it.second) } }.build()
                val form = request.body?.utf8().orEmpty()
                return when (request.url.encodedPath) {
                    "/api/auth/app" -> if (own) answer(200, """{"enabled":true,"demo_mode":false,"issuer":"$home/auth/app","client_id":"caley-app","resource":"$home","scopes":[]}""") else if (proxyClosed) answer(302, "", "Location" to "https://auth.example/") else
                        answer(200, """{"enabled":true,"demo_mode":false,"issuer":"$home","client_id":"caley-app","resource":"https://caley.example/api","scopes":["caley"]}""")
                    "/.well-known/openid-configuration" -> answer(200, """{"issuer":"$home","authorization_endpoint":"$home/authorize","token_endpoint":"$home/token"}""")
                    "/auth/app/.well-known/openid-configuration" -> answer(200, """{"issuer":"$home/auth/app","authorization_endpoint":"$home/auth/app/authorize","token_endpoint":"$home/auth/app/token"}""")
                    "/auth/app/revoke" -> { ended = form; answer(200) }
                    "/token", "/auth/app/token" -> when {
                        "grant_type=authorization_code" in form -> answer(200, """{"access_token":"a0","refresh_token":"r0","expires_in":3600}""")
                        !renews -> answer(400, """{"error":"invalid_grant"}""")
                        else -> { valid = "a${renewals.incrementAndGet()}"; answer(200, """{"access_token":"$valid","refresh_token":"r${renewals.get()}","expires_in":3600}""") }
                    }
                    "/auth/app" -> if (request.headers["Authorization"] != "Bearer $valid" || request.headers["X-Auth-Token"] != valid) answer(401)
                        else answer(204, "", "Set-Cookie" to "id=s${++session}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=604800")
                    "/api/user" -> when {
                        request.headers["X-Auth-Token"] != valid -> answer(302, "", "Location" to "https://auth.example/")
                        request.headers["Cookie"] != "id=s$session" || session == 0 -> answer(401)
                        else -> answer(200, """{"display_name":"Ann","something_new":1}""")
                    }
                    else -> answer(404)
                }
            }
        }
        web.start()
    }

    @AfterTest fun stop() = web.close()

    @Test fun `one sign-in opens the proxy and Caley`() = runBlocking {
        val signIn = SignIn()
        val (server, config) = signIn.find(home)
        val pending = signIn.start(server, config)
        val url = pending.url.toHttpUrl()
        assertEquals("https://caley.example/api", url.queryParameter("resource"))
        assertEquals("openid profile email offline_access caley", url.queryParameter("scope"))
        assertEquals(SignIn.challenge(pending.verifier), url.queryParameter("code_challenge"))
        // another app's answer, or an old one
        assertFailsWith<SignInError> { signIn.finish(pending, "${SignIn.REDIRECT}?code=x&state=other") }
        assertEquals(SignInError.Why.CANCELLED, assertFailsWith<SignInError> { signIn.finish(pending, "${SignIn.REDIRECT}?error=access_denied&state=${pending.state}") }.why)
        val vault = MemoryVault(signIn.finish(pending, "${SignIn.REDIRECT}?code=x&state=${pending.state}"))
        val client = Client(vault)
        assertEquals("Ann", client.read<User>(client.url("/api/user")).displayName)
        assertEquals("id=s1", vault.session)
        // the session was lost, the token is still good
        session = 5
        client.read<User>(client.url("/api/user"))
        assertEquals(0, renewals.get())
        // the token is no longer taken: renewed, by one request for all
        valid = "gone"
        val answers = (1..6).map { Thread { runBlocking { client.read<User>(client.url("/api/user")) } }.apply { start() } }
        answers.forEach { it.join() }
        assertEquals("Ann", client.read<User>(client.url("/api/user")).displayName)
        assertEquals("a1", vault.tokens?.access)
        assertEquals("r1", vault.tokens?.refresh)
        // the provider ends it
        valid = "gone"; renews = false
        assertFailsWith<SignedOut> { client.read<User>(client.url("/api/user")) }
        Unit
    }

    @Test fun `without a client at the provider Caley signs in itself`() = runBlocking {
        own = true
        val signIn = SignIn(device = "Pixel 9")
        val (server, config) = signIn.find(home)
        val pending = signIn.start(server, config)
        val url = pending.url.toHttpUrl()
        assertEquals("/auth/app/authorize", url.encodedPath)
        assertEquals("Pixel 9", url.queryParameter("device"))
        val vault = MemoryVault(signIn.finish(pending, "${SignIn.REDIRECT}?code=x&state=${pending.state}&iss=${home}/auth/app"))
        val client = Client(vault)
        assertEquals("Ann", client.read<User>(client.url("/api/user")).displayName)
        valid = "gone"
        client.read<User>(client.url("/api/user"))
        assertEquals("r1", vault.tokens?.refresh)
        signIn.end(vault.tokens!!)
        assertEquals("token=r1", ended)
        // a sign-in at the provider is not Caley's to end, and the provider is not told the phone's name
        own = false; ended = null
        val other = signIn.start(server, signIn.find(home).second)
        assertNull(other.url.toHttpUrl().queryParameter("device"))
        signIn.end(signIn.finish(other, "${SignIn.REDIRECT}?code=x&state=${other.state}"))
        assertNull(ended)
    }

    @Test fun `the token never goes to another server`() {
        val client = Client(MemoryVault(Tokens("https://caley.example", access = "secret")))
        assertFailsWith<java.io.IOException> { runBlocking { client.get(web.url("/api/user")) } }
        assertEquals(0, web.requestCount)
    }

    @Test fun `says what is wrong with an address`() = runBlocking {
        val signIn = SignIn()
        suspend fun why(typed: String) = assertFailsWith<SignInError> { signIn.find(typed) }.why
        assertEquals(SignInError.Why.ADDRESS, why(" "))
        assertEquals(SignInError.Why.ADDRESS, why("http://caley.example"))
        assertEquals(SignInError.Why.UNREACHABLE, why("http://localhost:1"))
        proxyClosed = true
        assertEquals(SignInError.Why.PROXY, why(home))
        assertEquals("https://caley.example", SignIn.origin("caley.example/en/mail/?x=1"))
        assertEquals("https://caley.example:8443", SignIn.origin("https://caley.example:8443/"))
        assertNull(SignIn.origin("not an address"))
        assertTrue(SignIn.isSafe("http://localhost:3000".toHttpUrl()))
        assertFalse(SignIn.isSafe("http://192.168.1.2".toHttpUrl()))
    }
}
