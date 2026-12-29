package app.caley

import android.content.Context
import android.webkit.JavascriptInterface
import app.caley.core.Drawing
import app.caley.core.json
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

/** Mermaid diagrams, drawn on the phone by what draws them on the web (frontend/app-diagram, in a page that is not shown). */
class Mermaid(context: Context) {
    private val asked = ConcurrentHashMap<String, CompletableDeferred<String?>>()
    private val count = AtomicInteger()

    private val page: HiddenPage = HiddenPage(context, "diagram", object {
        @JavascriptInterface fun ready() = page().ready()
        @JavascriptInterface fun drawn(id: String, answer: String?) { asked.remove(id)?.complete(answer) }
    }) { asked.values.forEach { it.complete(null) }; asked.clear() }

    private fun page() = page

    /** The diagram, to fit `width` where its kind can, or what is wrong with it; an [IOException] when it cannot be drawn here. */
    suspend fun draw(text: String, dark: Boolean, width: Int): Drawing {
        val id = "${count.incrementAndGet()}"
        val answer = CompletableDeferred<String?>()
        asked[id] = answer
        try {
            page.run("draw(${JSONObject.quote(id)}, ${JSONObject.quote(text)}, $dark, $width)")
            return json.decodeFromString(withTimeoutOrNull(20_000) { answer.await() } ?: throw IOException("not drawn"))
        } finally {
            asked.remove(id)
        }
    }
}
