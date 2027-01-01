package app.caley.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import okhttp3.Cookie
import okhttp3.Call
import okhttp3.Callback
import okhttp3.CookieJar
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import kotlinx.coroutines.suspendCancellableCoroutine
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resumeWithException

internal suspend fun <T> io(block: suspend () -> T): T = withContext(Dispatchers.IO) { block() }

/** The server answered, but not with what was asked for. */
class HttpError(val status: Int, val detail: String) : Exception("HTTP $status $detail") {
    /** worth trying again later: the server's trouble, not the request's */
    val passing get() = status >= 500 || status == 408 || status == 429
}

/** The sign-in is over: the provider no longer renews it. */
class SignedOut : Exception("signed out")

/** Where the app keeps what it signed in with (encrypted, on Android: app/…/Keys.kt). */
interface Vault {
    var tokens: Tokens?
    /** the session's cookie, `name=value` */
    var session: String?
    /** a sign-in the browser is busy with: Android may end the app meanwhile */
    var pending: Pending?

    /** Text made unreadable outside this app on this phone, and back; null when it can no longer be opened. */
    fun seal(text: String): String = text
    fun open(sealed: String): String? = sealed
}

class MemoryVault(override var tokens: Tokens? = null, override var session: String? = null, override var pending: Pending? = null) : Vault

/**
 * Requests to the signed-in server. Each carries the provider's token (`X-Auth-Token`, for a proxy such as authward) and
 * Caley's session cookie; a 401 renews both, once, and tries again. Neither ever goes to another server.
 */
class Client(private val vault: Vault, base: OkHttpClient = OkHttpClient(), private val signIn: SignIn = SignIn(base)) {
    val server: String get() = vault.tokens?.server ?: throw SignedOut()

    private val lock = Any()

    // the session cookie is `Secure`, which OkHttp keeps from http://localhost: kept here by name, for the one server
    private val cookies = object : CookieJar {
        override fun saveFromResponse(url: HttpUrl, cookies: List<Cookie>) {
            if (!isServer(url)) return
            cookies.firstOrNull { it.name == "id" }?.let { vault.session = if (it.expiresAt < System.currentTimeMillis()) null else "id=${it.value}" }
        }

        override fun loadForRequest(url: HttpUrl) = emptyList<Cookie>()
    }

    val http: OkHttpClient = base.newBuilder()
        .cookieJar(cookies)
        // a proxy's redirect to its sign-in page is a refusal, not an answer
        .followRedirects(false)
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .addInterceptor { chain ->
            val request = chain.request()
            if (!isServer(request.url)) throw IOException("not the server: ${request.url.host}")
            val used = vault.session
            val answer = chain.proceed(signed(request))
            if (answer.code != 401 && !answer.isRedirect) return@addInterceptor answer
            answer.close()
            enter(used)
            chain.proceed(signed(request))
        }
        .build()

    // the sign-in's own requests, which must not start another one
    private val plain = http.newBuilder().apply { interceptors().clear() }.build()

    private fun isServer(url: HttpUrl): Boolean {
        val home = vault.tokens?.server?.toHttpUrl() ?: return false
        return url.scheme == home.scheme && url.host == home.host && url.port == home.port
    }

    private fun signed(request: Request): Request = request.newBuilder().apply {
        vault.session?.let { header("Cookie", it) }
        vault.tokens?.access?.ifEmpty { null }?.let { header("X-Auth-Token", it) }
    }.build()

    /** Makes a new session, renewing the token when it is due; `used` is the session that was refused. */
    fun enter(used: String? = vault.session) = synchronized(lock) {
        // another request has done it meanwhile
        if (used != null && vault.session != null && vault.session != used) return@synchronized
        var tokens = vault.tokens ?: throw SignedOut()
        if (tokens.demo) {
            // a public demo gives everyone a copy of their own for a while: signing in again would be somebody new, whom
            // nothing on the phone belongs to
            if (used != null) throw SignedOut()
            val request = Request.Builder().url("${tokens.server}/auth/login").post(EMPTY).build()
            plain.newCall(request).execute().use { if (!it.isSuccessful) throw HttpError(it.code, "demo") }
            return@synchronized
        }
        var renewed = false
        if (System.currentTimeMillis() / 1000 > tokens.expires - 60) {
            tokens = signIn.renew(tokens) ?: throw SignedOut()
            vault.tokens = tokens
            renewed = true
        }
        if (exchange(tokens)) return@synchronized
        // not due by this phone's clock, and refused all the same
        if (renewed) throw SignedOut()
        tokens = signIn.renew(tokens) ?: throw SignedOut()
        vault.tokens = tokens
        if (!exchange(tokens)) throw SignedOut()
    }

    /** The token for a session; false when it is refused. */
    private fun exchange(tokens: Tokens): Boolean {
        val request = Request.Builder().url("${tokens.server}/auth/app").post(EMPTY)
            .header("Authorization", "Bearer ${tokens.access}").header("X-Auth-Token", tokens.access).build()
        return plain.newCall(request).execute().use {
            if (it.code == 401 || it.isRedirect) return false
            if (!it.isSuccessful) throw HttpError(it.code, it.body.string().take(200))
            true
        }
    }

    // ── Requests ─────────────────────────────────────────────────────────────

    fun url(path: String, vararg params: Pair<String, Any?>): HttpUrl = "$server$path".toHttpUrl().newBuilder().apply {
        for ((name, value) in params) when (value) {
            null -> {}
            is Iterable<*> -> value.forEach { addQueryParameter(name, it.toString()) }
            else -> addQueryParameter(name, value.toString())
        }
    }.build()

    fun execute(request: Request): Response {
        val answer = http.newCall(request).execute()
        if (answer.isSuccessful || answer.code == 304) return answer
        answer.use { throw HttpError(it.code, runCatching { it.body.string().take(500) }.getOrDefault("")) }
    }

    private val sizes = java.util.concurrent.ConcurrentHashMap<HttpUrl, Long>()
    /** How large what is at `url` is, for what never changes: asked once. */
    suspend fun size(url: HttpUrl): Long? = sizes[url] ?: io {
        // (as it is stored: OkHttp would ask for it compressed)
        execute(Request.Builder().url(url).head().header("Accept-Encoding", "identity").build()).use { it.header("Content-Length")?.toLongOrNull() }
    }?.also { sizes[url] = it }

    /** A GET's body and ETag; null when it is still the one `etag` names. */
    suspend fun get(url: HttpUrl, etag: String? = null): Pair<ByteArray, String?>? = io {
        val request = Request.Builder().url(url).apply { etag?.let { header("If-None-Match", it) } }.build()
        execute(request).use { if (it.code == 304) null else it.body.bytes() to it.header("ETag") }
    }

    suspend inline fun <reified T> read(url: HttpUrl): T = json.decodeFromString(get(url)!!.first.decodeToString())

    /** A write; the body as JSON, or none. Its answer as text. */
    suspend fun send(method: String, url: HttpUrl, body: JsonElement?, headers: Map<String, String> = emptyMap()): String =
        send(method, url, body?.toString()?.toRequestBody(JSON), headers)

    suspend fun send(method: String, url: HttpUrl, body: RequestBody?, headers: Map<String, String> = emptyMap()): String = io {
        val content = body ?: if (method == "GET" || method == "DELETE") null else EMPTY
        val request = Request.Builder().url(url).method(method, content).apply { headers.forEach { (k, v) -> header(k, v) } }.build()
        execute(request).use { it.body.string() }
    }

    /** A POST (or `method`) of a large body: the answer may take long after its last byte, and one that is given up is broken off. */
    suspend fun upload(url: HttpUrl, body: RequestBody, headers: Map<String, String> = emptyMap(), method: String = "POST"): String {
        val call = http.newBuilder().readTimeout(10, TimeUnit.MINUTES).writeTimeout(2, TimeUnit.MINUTES).build().newCall(Request.Builder().url(url).method(method, body).apply { headers.forEach { (k, v) -> header(k, v) } }.build())
        return suspendCancellableCoroutine { waiting ->
            waiting.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) { waiting.resumeWithException(e) }
                override fun onResponse(call: Call, response: Response) {
                    val got = runCatching { response.use { val text = it.body.string(); if (it.isSuccessful) text else throw HttpError(it.code, text.take(500)) } }
                    waiting.resumeWith(got)
                }
            })
        }
    }

    companion object {
        val JSON = "application/json".toMediaType()
        private val EMPTY = ByteArray(0).toRequestBody()
    }
}
