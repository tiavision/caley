package app.caley.ui

import android.annotation.SuppressLint
import android.content.res.AssetManager
import android.graphics.Color as AndroidColor
import android.net.Uri
import android.view.ContextThemeWrapper
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.caley.Caley
import app.caley.core.Html
import app.caley.core.MailRef
import app.caley.imageType
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.ByteArrayInputStream
import java.io.IOException

/** where the mail page seems to be: `.invalid` names no host, every request there is answered below */
private const val MAIL_PAGE = "https://mail.invalid"

/** where its links go (frontend/app-mail/src/main.ts), so that the app gets them */
private const val LINK_HOST = "link.invalid"

/**
 * A mail's HTML, shown by the web's own reader: a page built from frontend/app-mail into the app's assets, whose script
 * reads the HTML and builds what is safe of it. Only that script runs (the policy; the reader makes elements, no markup),
 * and there is no network: the page, the mail and its images are requests answered here, the images with what the server
 * or the phone has (the mail's own ones, remote ones from the origins allowed). [open] gets a link tapped and, when it is
 * to be asked about first, what it claims to be. [lost]: the mail cannot be shown so.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable internal fun HtmlView(ref: MailRef, html: String, allowed: Set<String>, open: (url: String, says: String?) -> Unit, lost: () -> Unit) {
    val caley = LocalCaley.current
    val dark = LocalDark.current
    val go by rememberUpdatedState(open)
    val end by rememberUpdatedState(lost)
    // as high as it was until it is drawn again: gone back to, the screen is where it was scrolled to
    var height by rememberSaveable(ref.key) { mutableIntStateOf(0) }
    key(html, dark, allowed) {
        var drawn by remember { mutableStateOf(false) }
        // a web view too old for the page draws nothing
        LaunchedEffect(Unit) { delay(10_000); if (!drawn) end() }
        val room = if (drawn) 40.dp else with(LocalDensity.current) { height.toDp() }.coerceAtLeast(40.dp)
        AndroidView(
            { context ->
                // the theme of its context is the page's `prefers-color-scheme`
                WebView(ContextThemeWrapper(context, if (dark) android.R.style.Theme_Material_NoActionBar else android.R.style.Theme_Material_Light_NoActionBar)).apply {
                    settings.apply {
                        javaScriptEnabled = true
                        domStorageEnabled = false
                        allowFileAccess = false
                        allowContentAccess = false
                        setGeolocationEnabled(false)
                        cacheMode = WebSettings.LOAD_NO_CACHE
                        useWideViewPort = true
                        builtInZoomControls = true
                        displayZoomControls = false
                        textZoom = (resources.configuration.fontScale * 100).toInt()
                    }
                    isVerticalScrollBarEnabled = false
                    setBackgroundColor(AndroidColor.TRANSPARENT)
                    webViewClient = object : WebViewClient() {
                        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                            val url = request.url
                            if (url.host == LINK_HOST) url.getQueryParameter("href")?.let { go(it, url.getQueryParameter("says")?.ifEmpty { null }) }
                            return true
                        }
                        // unanswered, it would take the app with it
                        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean { end(); return true }
                        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                            val url = request.url
                            if (url.scheme != "https" || url.authority != MAIL_PAGE.removePrefix("https://")) return NOTHING()
                            return when (val path = url.path.orEmpty()) {
                                "/" -> asset(view.context.assets, "/index.html")
                                "/message" -> answer("application/json", buildJsonObject { put("html", html) }.toString().encodeToByteArray())
                                "/image" -> image(caley, ref, url, allowed)
                                // (its height follows a moment later)
                                "/drawn" -> { view.postDelayed({ drawn = true }, 400); answer("text/plain", ByteArray(0)) }
                                else -> if (path.startsWith("/assets/") && ".." !in path) asset(view.context.assets, path) else NOTHING()
                            }
                        }
                    }
                    loadUrl("$MAIL_PAGE/")
                }
            },
            Modifier.fillMaxWidth().heightIn(min = room).onSizeChanged { if (drawn) height = it.height },
            onRelease = { it.destroy() },
        )
    }
}

private val NOTHING = { WebResourceResponse("text/plain", null, 404, "Not found", emptyMap(), ByteArrayInputStream(ByteArray(0))) }

private const val POLICY = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'none'; base-uri 'none'"

private fun answer(type: String, bytes: ByteArray) = WebResourceResponse(type, "utf-8", 200, "OK", mapOf("Content-Security-Policy" to POLICY, "Cache-Control" to "no-store"), ByteArrayInputStream(bytes))

private fun asset(assets: AssetManager, path: String): WebResourceResponse {
    val type = when (path.substringAfterLast('.')) { "html" -> "text/html"; "js" -> "text/javascript"; "css" -> "text/css"; else -> return NOTHING() }
    return try { answer(type, assets.open("mail$path").use { it.readBytes() }) } catch (_: IOException) { NOTHING() }
}

private fun image(caley: Caley, ref: MailRef, asked: Uri, allowed: Set<String>): WebResourceResponse {
    val bytes = runCatching {
        runBlocking {
            val cid = asked.getQueryParameter("cid")
            val url = asked.getQueryParameter("url")
            when {
                cid != null -> caley.repo.mailImage(ref, cid)
                url != null && Html.origin(url) in allowed -> caley.repo.remoteImage(url)
                else -> null
            }
        }
    }.getOrNull()
    val type = bytes?.let(::imageType)
    // (in place of one not loaded a transparent pixel, as the server's proxy answers: no broken images)
    return if (type == null) answer("image/gif", PIXEL) else answer(type, bytes)
}

private val PIXEL = android.util.Base64.decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7", android.util.Base64.DEFAULT)
