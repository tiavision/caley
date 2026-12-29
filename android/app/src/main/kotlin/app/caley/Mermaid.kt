package app.caley

import android.content.Context
import app.caley.core.Drawing
import app.caley.core.json
import org.json.JSONObject

/** Mermaid diagrams, drawn on the phone by what draws them on the web (frontend/app-diagram, in a page that is not shown). */
class Mermaid(context: Context) {
    private val page = DrawingPage(context, "diagram")

    /** The diagram, to fit `width` where its kind can, or what is wrong with it; an [java.io.IOException] when it cannot be drawn here. */
    suspend fun draw(text: String, dark: Boolean, width: Int): Drawing =
        json.decodeFromString(page.draw(JSONObject.quote(text), "$dark", "$width"))
}
