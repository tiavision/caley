package app.caley.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import okhttp3.FormBody
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.IOException
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64

/** Where the app signs in for a server: `GET /api/auth/app`. */
@Serializable data class SignInConfig(
    @SerialName("demo_mode") val demo: Boolean = false,
    val issuer: String? = null,
    @SerialName("client_id") val clientId: String? = null,
    val resource: String? = null,
    val scopes: List<String> = emptyList(),
)

/** The provider's addresses, from its discovery document. */
@Serializable data class Provider(
    val issuer: String,
    @SerialName("authorization_endpoint") val authorize: String,
    @SerialName("token_endpoint") val token: String,
)

/** A sign-in under way: kept until the browser comes back, which may be in another run of the app. */
@Serializable data class Pending(val server: String, val config: SignInConfig, val provider: Provider, val state: String, val verifier: String, val url: String)

/** What the app keeps of a sign-in. The access token is for Caley's resource only; the refresh token renews it. */
@Serializable data class Tokens(
    val server: String,
    val demo: Boolean = false,
    val clientId: String = "",
    val tokenUrl: String = "",
    val access: String = "",
    val refresh: String? = null,
    /** epoch seconds */
    val expires: Long = 0,
)

@Serializable private data class TokenAnswer(
    @SerialName("access_token") val access: String,
    @SerialName("refresh_token") val refresh: String? = null,
    @SerialName("expires_in") val expiresIn: Long = 3600,
)

/** Why a sign-in did not work, for the sign-in screen to say. */
class SignInError(val why: Why, detail: String? = null, cause: Throwable? = null) : Exception(detail ?: why.name, cause) {
    enum class Why { ADDRESS, UNREACHABLE, NOT_CALEY, PROXY, NOT_SET_UP, PROVIDER, REFUSED, CANCELLED, /** in the phone's own network, which Android keeps the app from */ HOME }
}

/**
 * The one sign-in: in the phone's browser, at who the server names as the issuer (PKCE). That is the identity provider,
 * where it has a public client for the app: the token it gives is made for Caley (`resource`, RFC 8707), and the proxy in
 * front of Caley (authward) takes the same one. Otherwise it is Caley itself (backend/src/app_auth/own.rs), whose usual
 * sign-in the browser then shows; `device` is what its settings call this phone.
 */
class SignIn(http: OkHttpClient = OkHttpClient(), private val device: String = "") {
    private val http = http.newBuilder().followRedirects(false).build()

    /** Asks the server at `typed` (what the user wrote) how to sign in. */
    suspend fun find(typed: String): Pair<String, SignInConfig> = io {
        val origin = origin(typed) ?: throw SignInError(SignInError.Why.ADDRESS)
        val request = Request.Builder().url("$origin/api/auth/app").header("Accept", "application/json").build()
        val answer = try {
            http.newCall(request).execute()
        } catch (e: IOException) {
            throw SignInError(SignInError.Why.UNREACHABLE, e.message, e)
        }
        answer.use {
            // a proxy with a sign-in of its own answers for Caley: a redirect to it, or a refusal
            if (it.isRedirect || it.code == 401 || it.code == 403) throw SignInError(SignInError.Why.PROXY)
            if (!it.isSuccessful) throw SignInError(SignInError.Why.NOT_CALEY, "HTTP ${it.code}")
            val config = runCatching { json.decodeFromString<SignInConfig>(it.body.string()) }
                .getOrElse { e -> throw SignInError(SignInError.Why.NOT_CALEY, e.message, e) }
            if (!config.demo && (config.issuer == null || config.clientId == null || config.resource == null)) throw SignInError(SignInError.Why.NOT_SET_UP)
            origin to config
        }
    }

    /** Starts a sign-in: its `url` is for the browser. */
    suspend fun start(server: String, config: SignInConfig): Pending = io {
        val issuer = config.issuer!!
        if (!isSafe(issuer.toHttpUrlOrNull())) throw SignInError(SignInError.Why.PROVIDER, issuer)
        val request = Request.Builder().url("${issuer.trimEnd('/')}/.well-known/openid-configuration").build()
        val provider = try {
            http.newCall(request).execute().use {
                if (!it.isSuccessful) throw IOException("HTTP ${it.code}")
                json.decodeFromString<Provider>(it.body.string())
            }
        } catch (e: Exception) {
            throw SignInError(SignInError.Why.PROVIDER, e.message, e)
        }
        if (provider.issuer != issuer || !isSafe(provider.authorize.toHttpUrlOrNull()) || !isSafe(provider.token.toHttpUrlOrNull())) {
            throw SignInError(SignInError.Why.PROVIDER, provider.issuer)
        }
        val state = random()
        val verifier = random()
        val scopes = (listOf("openid", "profile", "email", "offline_access") + config.scopes).distinct()
        val url = provider.authorize.toHttpUrl().newBuilder()
            .addQueryParameter("response_type", "code")
            .addQueryParameter("client_id", config.clientId)
            .addQueryParameter("redirect_uri", REDIRECT)
            .addQueryParameter("scope", scopes.joinToString(" "))
            .addQueryParameter("resource", config.resource)
            .addQueryParameter("state", state)
            .addQueryParameter("code_challenge", challenge(verifier))
            .addQueryParameter("code_challenge_method", "S256")
            // (a provider has no use for the phone's name)
            .apply { if (issuer == ownIssuer(server)) addQueryParameter("device", device) }
            .build()
        Pending(server, config, provider, state, verifier, url.toString())
    }

    /** The browser came back at `redirect`: the code for the tokens. */
    suspend fun finish(pending: Pending, redirect: String): Tokens = io {
        // (the scheme is not one HttpUrl reads; its query is)
        val query = "https://app/?${redirect.substringAfter('?', "").substringBefore('#')}".toHttpUrl()
        if (!redirect.startsWith(REDIRECT) || query.queryParameter("state") != pending.state) throw SignInError(SignInError.Why.REFUSED, "state")
        query.queryParameter("iss")?.let { if (it != pending.provider.issuer) throw SignInError(SignInError.Why.REFUSED, "iss") }
        query.queryParameter("error")?.let {
            throw SignInError(if (it == "access_denied") SignInError.Why.CANCELLED else SignInError.Why.REFUSED, query.queryParameter("error_description") ?: it)
        }
        val code = query.queryParameter("code") ?: throw SignInError(SignInError.Why.REFUSED, "code")
        val form = FormBody.Builder().add("grant_type", "authorization_code").add("code", code)
            .add("redirect_uri", REDIRECT).add("client_id", pending.config.clientId!!).add("code_verifier", pending.verifier).build()
        try {
            tokens(pending.server, pending.config.clientId, pending.provider.token, form, null)
        } catch (e: IOException) {
            throw SignInError(SignInError.Why.PROVIDER, e.message, e)
        }
    }

    /** Renews the tokens; null when the provider no longer does (the user signs in again). A failed connection throws. */
    fun renew(tokens: Tokens): Tokens? {
        val refresh = tokens.refresh ?: return null
        val form = FormBody.Builder().add("grant_type", "refresh_token").add("refresh_token", refresh).add("client_id", tokens.clientId).build()
        return try {
            tokens(tokens.server, tokens.clientId, tokens.tokenUrl, form, refresh)
        } catch (_: SignInError) {
            null
        }
    }

    /** Ends a sign-in that Caley itself gave; one at the provider ends there. Best effort: without a connection it stays in Caley's settings. */
    suspend fun end(tokens: Tokens) = io {
        val refresh = tokens.refresh
        if (refresh != null && tokens.tokenUrl == "${ownIssuer(tokens.server)}/token") runCatching {
            http.newCall(Request.Builder().url("${ownIssuer(tokens.server)}/revoke").post(FormBody.Builder().add("token", refresh).build()).build()).execute().close()
        }
        Unit
    }

    private fun tokens(server: String, clientId: String, url: String, form: FormBody, refresh: String?): Tokens =
        http.newCall(Request.Builder().url(url).header("Accept", "application/json").post(form).build()).execute().use {
            val body = it.body.string()
            // 400 and 401 are the provider's answer about this grant; anything else may pass
            if (it.code == 400 || it.code == 401) throw SignInError(SignInError.Why.REFUSED, body.take(300))
            if (!it.isSuccessful) throw IOException("HTTP ${it.code}")
            val answer = try {
                json.decodeFromString<TokenAnswer>(body)
            } catch (e: IllegalArgumentException) {
                throw IOException("no token in the answer", e)
            }
            Tokens(server, false, clientId, url, answer.access, answer.refresh ?: refresh, System.currentTimeMillis() / 1000 + answer.expiresIn)
        }

    companion object {
        /** The address the provider sends the browser back to (the app's manifest has it, and the client at the provider). */
        const val REDIRECT = "app.caley://signed-in"

        /** What the user typed as an origin: https unless they wrote http, which only this device may be reached by. */
        fun origin(typed: String): String? {
            val text = typed.trim().trimEnd('/')
            if (text.isEmpty()) return null
            val url = (if ("://" in text) text else "https://$text").toHttpUrlOrNull() ?: return null
            if (!isSafe(url)) return null
            return url.newBuilder().encodedPath("/").query(null).fragment(null).username("").password("").build().toString().trimEnd('/')
        }

        /** https, or this device itself (a server under development) */
        fun isSafe(url: HttpUrl?) = url != null && (url.isHttps || url.host == "localhost" || url.host == "127.0.0.1")

        /** Caley as the issuer of the app's sign-in. */
        private fun ownIssuer(server: String) = "$server/auth/app"

        private fun random() = ByteArray(32).also { SecureRandom().nextBytes(it) }.let { url64(it) }
        internal fun challenge(verifier: String) = url64(MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray(Charsets.US_ASCII)))
        private fun url64(bytes: ByteArray) = Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
    }
}
