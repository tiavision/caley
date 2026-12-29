package app.caley

import android.content.Context
import app.caley.core.Formula
import app.caley.core.FormulaText
import app.caley.core.json
import kotlinx.serialization.encodeToString

/** Lays out wiki pages' formulas by what does it on the web (Typlet: frontend/app-formula, in a page that is not shown); ui/Formula.kt draws them. */
class Formulas(context: Context) {
    private val page = DrawingPage(context, "formula", reads = true)
    private val scale = context.resources.displayMetrics.run { density * 16 * 1.5f }

    /** Each of them, in their order; an [java.io.IOException] when that cannot be done here. */
    suspend fun layOut(formulas: List<FormulaText>): List<Formula> = json.decodeFromString(page.draw(json.encodeToString(formulas), "$scale"))
}
