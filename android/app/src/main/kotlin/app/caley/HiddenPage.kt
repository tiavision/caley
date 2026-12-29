package app.caley

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.AssetManager
import android.view.View
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import java.io.ByteArrayInputStream
import java.io.IOException

/**
 * A page of the app's own assets (`folder`, built from the frontend) that runs the web's code without being shown. It has
 * no network: it gets its own files, what `serve` answers, and `app` is all it can call. Made at the first use; one whose process ended is made
 * anew at the next.
 */
@SuppressLint("SetJavaScriptEnabled", "JavascriptInterface")
class HiddenPage(
    private val context: Context, private val folder: String, private val bridge: Any,
    /** what it is loaded with (`?…`) */
    private val query: () -> String = { "" },
    /** answers requests of its own beside its files; without it, it makes none */
    private val serve: ((WebResourceRequest) -> WebResourceResponse?)? = null,
    private val lost: () -> Unit,
) {
    private var page: WebView? = null
    private var ready = CompletableDeferred<Unit>()

    /** the page said it is ready (its `app.ready()`) */
    fun ready() { ready.complete(Unit) }

    /** Runs `script` in the page once that is ready; throws when it does not come up. */
    suspend fun run(script: String) = withContext(Dispatchers.Main) {
        val view = page ?: make().also { page = it }
        try {
            withTimeout(20_000) { ready.await() }
        } catch (e: kotlinx.coroutines.TimeoutCancellationException) {
            drop()
            throw IOException("the page did not start", e)
        }
        view.evaluateJavascript(script, null)
    }

    /** ends it, with all it has in memory (on the main thread) */
    fun drop() {
        page?.destroy()
        page = null
        ready = CompletableDeferred()
        lost()
    }

    private fun make() = WebView(context).apply {
        settings.apply {
            javaScriptEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            domStorageEnabled = false
        }
        // a size to measure in: it is in no window
        val metrics = resources.displayMetrics
        measure(View.MeasureSpec.makeMeasureSpec(metrics.widthPixels, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(metrics.heightPixels, View.MeasureSpec.EXACTLY))
        layout(0, 0, metrics.widthPixels, metrics.heightPixels)
        addJavascriptInterface(bridge, "app")
        webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean { drop(); return true }
            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                val url = request.url
                if (url.scheme != "https" || url.authority != "$folder.invalid") return nothing()
                return serve?.invoke(request) ?: asset(context.assets, folder, url.path.orEmpty().let { if (it == "/") "/index.html" else it }, if (serve == null) POLICY else "$POLICY; connect-src 'self'")
            }
        }
        loadUrl("https://$folder.invalid/${query()}")
    }

    private companion object { const val POLICY = "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src data:; form-action 'none'; base-uri 'none'" }
}

internal fun nothing() = WebResourceResponse("text/plain", null, 404, "Not found", emptyMap(), ByteArrayInputStream(ByteArray(0)))

internal fun answer(type: String, bytes: ByteArray, policy: String) =
    WebResourceResponse(type, "utf-8", 200, "OK", mapOf("Content-Security-Policy" to policy, "Cache-Control" to "no-store"), ByteArrayInputStream(bytes))

/** A file of a page in the app's assets. */
internal fun asset(assets: AssetManager, folder: String, path: String, policy: String): WebResourceResponse {
    val type = when (path.substringAfterLast('.')) { "html" -> "text/html"; "js" -> "text/javascript"; "css" -> "text/css"; else -> return nothing() }
    return try { answer(type, assets.open(folder + path).use { it.readBytes() }, policy) } catch (_: IOException) { nothing() }
}
