package app.caley.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.MutableContextWrapper
import android.graphics.Color as AndroidColor
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.ContextThemeWrapper
import android.view.View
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
import app.caley.answer
import app.caley.asset
import app.caley.core.Html
import app.caley.core.ImageOrigins
import app.caley.core.MailContent
import app.caley.core.MailRef
import app.caley.imageType
import app.caley.nothing
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray

/** where the mail page seems to be: `.invalid` names no host, every request there is answered below */
private const val MAIL_PAGE = "https://mail.invalid"

/** where its links go (frontend/app-mail/src/main.ts), so that the app gets them */
private const val LINK_HOST = "link.invalid"

/**
 * A mail's HTML, shown by the web's own reader: a page built from frontend/app-mail into the app's assets, whose script
 * reads the HTML and builds what is safe of it. Only that script runs (the policy; the reader makes elements, no markup),
 * and there is no network: the page, the mail and its images are requests answered here, the images with what the server
 * or the phone has (the mail's own ones, remote ones from the origins allowed). [open] gets a link tapped and, when it is
 * to be asked about first, what it claims to be. [stands]: it is there, as high as it is. [lost]: the mail cannot be shown so.
 */
@Composable internal fun HtmlView(ref: MailRef, html: String, allowed: Set<String>, cids: Map<String, String>, open: (url: String, says: String?) -> Unit, stands: () -> Unit = {}, lost: () -> Unit) {
    val caley = LocalCaley.current
    val dark = LocalDark.current
    val go by rememberUpdatedState(open)
    val end by rememberUpdatedState(lost)
    val there by rememberUpdatedState(stands)
    // as high as it was until it is drawn again: gone back to, the screen is where it was scrolled to
    var height by rememberSaveable(ref.key) { mutableIntStateOf(0) }
    key(html, dark, allowed) {
        var told by remember { mutableStateOf(false) }
        var drawn by remember { mutableStateOf(false) }
        // its height follows a moment after the page said it
        LaunchedEffect(told) { if (told) { delay(400); drawn = true; there() } }
        // a web view too old for the page draws nothing
        LaunchedEffect(Unit) { delay(10_000); if (!drawn) end() }
        val room = if (drawn) 40.dp else with(LocalDensity.current) { height.toDp() }.coerceAtLeast(40.dp)
        AndroidView(
            { context ->
                val page = caley.mailPages.take(context, dark, html, allowed)
                page.show(MailShown(html, allowed, height > 0, { image(caley, ref, it, allowed, cids) }, { url, says -> go(url, says) }, { told = true }, { end() }))
                page.view
            },
            Modifier.fillMaxWidth().heightIn(min = room).onSizeChanged { if (told) { height = it.height; drawn = true; there() } },
            onRelease = { it.destroy() },
        )
    }
}

/**
 * A mail for the page: the origins it may ask images of ([again]: it was shown before and is to be as high at once, not its
 * beginning first), its images by the address the page asks for, and what the page reports.
 */
internal class MailShown(val html: String, val allowed: Set<String>, val again: Boolean, val image: (Uri) -> WebResourceResponse, val open: (url: String, says: String?) -> Unit, val drawn: () -> Unit, val lost: () -> Unit)

/**
 * The mail page in a web view of its own, which shows one mail. Loaded before there is one: starting a web view and the
 * page's script takes most of the time that opening a mail does.
 */
@SuppressLint("SetJavaScriptEnabled")
internal class MailPage(app: Context, val dark: Boolean) {
    private val context = MutableContextWrapper(themed(app))
    @Volatile private var shown: MailShown? = null
    private var loaded = false
    private var told = false
    private var drawn = false

    /** its process ended before it was used */
    var dead = false
        private set

    // the theme of its context is the page's `prefers-color-scheme`
    private fun themed(c: Context) = ContextThemeWrapper(c, if (dark) android.R.style.Theme_Material_NoActionBar else android.R.style.Theme_Material_Light_NoActionBar)

    val view: WebView = WebView(context).apply {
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
        // as wide as it will be: the page asks for its width before it reads a mail
        val width = View.MeasureSpec.makeMeasureSpec(resources.displayMetrics.widthPixels, View.MeasureSpec.EXACTLY)
        measure(width, View.MeasureSpec.makeMeasureSpec(resources.displayMetrics.heightPixels, View.MeasureSpec.EXACTLY))
        layout(0, 0, measuredWidth, measuredHeight)
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val url = request.url
                if (url.host == LINK_HOST) url.getQueryParameter("href")?.let { shown?.open?.invoke(it, url.getQueryParameter("says")?.ifEmpty { null }) }
                return true
            }
            override fun onPageFinished(view: WebView, url: String) { loaded = true; if (shown != null) tell() }
            // unanswered, it would take the app with it
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean { dead = true; shown?.lost?.invoke(); return true }
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                val url = request.url
                if (url.scheme != "https" || url.authority != MAIL_PAGE.removePrefix("https://")) return nothing()
                return when (val path = url.path.orEmpty()) {
                    "/" -> asset(view.context.assets, "mail", "/index.html", POLICY)
                    "/message" -> answer("application/json", buildJsonObject { put("html", shown?.html.orEmpty()); putJsonArray("images") { shown?.allowed?.forEach { add(it) } }; put("again", shown?.again == true) }.toString().encodeToByteArray(), POLICY)
                    "/image" -> shown?.image?.invoke(url) ?: nothing()
                    "/drawn" -> { view.post { drawn = true; shown?.drawn?.invoke() }; answer("text/plain", ByteArray(0), POLICY) }
                    else -> if (path.startsWith("/assets/") && ".." !in path) asset(view.context.assets, "mail", path, POLICY) else nothing()
                }
            }
        }
        loadUrl("$MAIL_PAGE/")
    }

    /** from here on it belongs to the screen */
    fun at(activity: Context) { context.baseContext = themed(activity) }

    /** Shows a mail; one it has already (its HTML is the same) is only another's to hear of from now on. */
    fun show(mail: MailShown) { shown = mail; if (dead) mail.lost() else if (drawn) mail.drawn() else if (loaded) tell() }

    private fun tell() { if (told) return; told = true; view.evaluateJavascript("document.body.dispatchEvent(new CustomEvent('mail'))", null) }
}

/** The next mail's page, made while there is time, and the page of the mail a finger is on. */
class MailPages(private val app: Context) {
    private class Expected(val page: MailPage, val html: String, val allowed: Set<String>)
    private var expected: Expected? = null

    private val hand = Handler(Looper.getMainLooper())
    private var next: MailPage? = null
    private var dark = false
    private val make = Runnable { if (next?.let { it.dead || it.dark != dark } != false) { next?.view?.destroy(); next = MailPage(app, dark) } }

    /** Has a page ready soon (called on the main thread, as the rest). */
    fun prepare(dark: Boolean) {
        this.dark = dark
        hand.removeCallbacks(make)
        hand.postDelayed(make, 700)
    }

    /** Draws a mail that is about to be opened; not where there is no page for it yet. */
    fun expect(caley: Caley, ref: MailRef, content: MailContent) {
        val html = content.parts.firstOrNull()?.html ?: return
        // (as Body counts them; when they are not known yet, the mail is drawn as it is opened)
        val origins = if (content.imageOrigins.isEmpty()) emptyList() else (caley.lately.get(caley.repo.origins.key) as? ImageOrigins ?: return).origins
        val allowed = content.imageOrigins intersect origins.toSet()
        if (expected?.let { it.html == html && it.allowed == allowed && !it.page.dead } == true) return
        val page = next?.takeIf { it.dark == dark && !it.dead } ?: return
        next = null
        expected?.page?.view?.destroy()
        expected = Expected(page, html, allowed)
        page.show(MailShown(html, allowed, false, { image(caley, ref, it, allowed) }, { _, _ -> }, {}, {}))
        prepare(dark)
    }

    internal fun take(context: Context, dark: Boolean, html: String, allowed: Set<String>): MailPage {
        val drawn = expected?.takeIf { it.html == html && it.allowed == allowed && it.page.dark == dark && !it.page.dead }?.page
        if (drawn != null) expected = null
        val page = drawn ?: next?.takeIf { it.dark == dark && !it.dead }?.also { next = null }
        prepare(dark)
        return (page ?: MailPage(app, dark)).also { it.at(context) }
    }

    fun drop() { hand.removeCallbacks(make); next?.view?.destroy(); next = null; expected?.page?.view?.destroy(); expected = null }
}

private const val POLICY = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; form-action 'none'; base-uri 'none'"

private fun image(caley: Caley, ref: MailRef, asked: Uri, allowed: Set<String>, cids: Map<String, String> = emptyMap()): WebResourceResponse {
    val bytes = runCatching {
        runBlocking {
            val cid = asked.getQueryParameter("cid")
            val url = asked.getQueryParameter("url")
            when {
                // (a decrypted mail's came out of it; the server knows none of them)
                cid != null && cid in cids -> android.util.Base64.decode(cids.getValue(cid).substringAfter(','), android.util.Base64.DEFAULT)
                cid != null -> caley.repo.mailImage(ref, cid)
                url != null && Html.origin(url) in allowed -> caley.repo.remoteImage(url)
                else -> null
            }
        }
    }.getOrNull()
    val type = bytes?.let(::imageType)
    // (in place of one not loaded a transparent pixel, as the server's proxy answers: no broken images)
    return if (type == null) answer("image/gif", PIXEL, POLICY) else answer(type, bytes, POLICY)
}

private val PIXEL = android.util.Base64.decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7", android.util.Base64.DEFAULT)
