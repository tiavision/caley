package app.caley.ui

import android.content.Context
import android.graphics.Color as AndroidColor
import android.util.Base64
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.caley.R
import app.caley.core.Drawing
import app.caley.core.HttpError
import app.caley.core.SignedOut
import java.io.IOException

private sealed interface Drawn {
    data object Busy : Drawn
    data object Failed : Drawn
    data class Here(val drawing: Drawing) : Drawn
}

/** A D2 diagram of a page, drawn by the server; its text where that cannot be. A tap opens it large. */
@Composable internal fun Diagram(text: String) {
    val caley = LocalCaley.current
    val dark = LocalDark.current
    val key = remember(text, dark) { Drawing.key(text, dark) }
    val drawn by produceState<Drawn>((caley.lately.get(key) as? Drawing)?.let { Drawn.Here(it) } ?: Drawn.Busy, key) {
        value = (caley.lately.get(key) as? Drawing)?.let { Drawn.Here(it) } ?: try {
            Drawn.Here(caley.repo.diagram(text, dark).also { caley.lately.put(key, it) })
        } catch (_: IOException) {
            Drawn.Failed
        } catch (_: HttpError) {
            Drawn.Failed
        } catch (_: SignedOut) {
            Drawn.Failed
        }
    }
    val drawing = (drawn as? Drawn.Here)?.drawing
    val svg = drawing?.svg
    val size = drawing?.size
    var gone by remember(key) { mutableStateOf(false) }
    if (svg == null || size == null || gone) Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        CodeBlock(text)
        val mistake = drawing?.mistake
        if (mistake != null) Problem(if (drawing.line > 0) stringResource(R.string.diagram_mistake_at, drawing.line, mistake) else stringResource(R.string.diagram_mistake, mistake))
        else if (drawn != Drawn.Busy) Problem(stringResource(R.string.diagram_error))
    } else {
        var large by remember { mutableStateOf(false) }
        val label = stringResource(R.string.diagram) + ": " + drawing.words
        val (w, h) = size
        // (a very long one is shown whole, small: it opens large)
        Box(Modifier.fillMaxWidth(), Alignment.Center) {
            Box(Modifier.widthIn(max = w.dp).fillMaxWidth().aspectRatio(maxOf(w / h, 0.5f)).clip(RoundedCornerShape(12.dp))) {
                Picture(svg, large = false, Modifier.fillMaxSize()) { gone = true }
                // the web view under it takes no touches of its own
                Box(Modifier.fillMaxSize().clickable(role = Role.Button) { large = true }.semantics { contentDescription = label })
            }
        }
        if (large) Dialog({ large = false }, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
                TopBar(stringResource(R.string.diagram), back = { large = false }, closes = true)
                Picture(svg, large = true, Modifier.weight(1f).fillMaxWidth().navigationBarsPadding().semantics { contentDescription = label }) { large = false; gone = true }
            }
        }
    }
}

@Composable private fun Problem(text: String) = Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)

/**
 * The drawing in a web view, since only a browser draws all D2 writes (its own fonts, styles, HTML in labels). As an
 * `<img>`, as on the web: whoever writes a page writes its diagrams, and nothing of an SVG in an image runs, leads
 * anywhere or loads anything.
 */
@Composable internal fun Picture(svg: String, large: Boolean, modifier: Modifier, lost: () -> Unit) = key(svg, large) {
    AndroidView({ picture(it, svg, large, lost) }, modifier, onRelease = { it.destroy() })
}

private fun picture(context: Context, svg: String, large: Boolean, lost: () -> Unit) = WebView(context).apply {
    settings.apply {
        javaScriptEnabled = false
        allowFileAccess = false
        allowContentAccess = false
        blockNetworkLoads = true
        useWideViewPort = true
        loadWithOverviewMode = true
        setSupportZoom(large)
        builtInZoomControls = large
        displayZoomControls = false
    }
    isVerticalScrollBarEnabled = false
    isHorizontalScrollBarEnabled = false
    setBackgroundColor(AndroidColor.TRANSPARENT)
    webViewClient = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean { lost(); return true }
    }
    val data = Base64.encodeToString(svg.encodeToByteArray(), Base64.NO_WRAP)
    loadDataWithBaseURL(
        null,
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\">" +
            "<meta name=\"viewport\" content=\"width=device-width\"><style>html,body{margin:0;height:100%}img{display:block;width:100%;height:100%;object-fit:contain}</style></head>" +
            "<body><img alt=\"\" src=\"data:image/svg+xml;base64,$data\"></body></html>",
        "text/html", "utf-8", null,
    )
}
