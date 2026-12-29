package app.caley.ui

import android.content.res.AssetManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.DashPathEffect
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffColorFilter
import android.graphics.RectF
import android.graphics.Typeface
import android.util.Base64
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import app.caley.Caley
import app.caley.R
import app.caley.core.Formula
import app.caley.core.FormulaText
import app.caley.core.Repository
import kotlinx.serialization.SerializationException
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap

/** The formulas of a page as they are laid out; without them (`laid` null) that is still to come. */
@Immutable internal class PageFormulas(private val laid: Map<FormulaText, Formula>?) {
    /** null: not yet; an empty one: it could not be laid out */
    fun of(text: String, block: Boolean): Formula? = if (laid == null) null else laid[FormulaText(text, block)] ?: Formula()

    companion object { val none = PageFormulas(emptyMap()) }
}

/** All of a page's formulas at once, so that the page moves once at most; at once where they were shown lately. */
@Composable internal fun pageFormulas(texts: List<FormulaText>, secret: Boolean): PageFormulas {
    if (texts.isEmpty()) return PageFormulas.none
    val caley = LocalCaley.current
    val laid by produceState(PageFormulas(lately(caley, texts, secret)), texts, secret) {
        value = PageFormulas(lately(caley, texts, secret) ?: try {
            texts.zip(caley.repo.formulas(texts, secret, caley.formulas::layOut)).toMap().also { if (Formula() !in it.values) caley.lately.put(latelyKey(texts, secret), it) }
        } catch (_: IOException) {
            emptyMap()
        } catch (_: SerializationException) {
            emptyMap()
        })
    }
    return laid
}

// (what is of an encrypted wiki goes when the vault locks: SealedWikis.forget)
private fun latelyKey(texts: List<FormulaText>, secret: Boolean) = (if (secret) Repository.SECRET else "") + Repository.formulasKey(texts)
@Suppress("UNCHECKED_CAST") private fun lately(caley: Caley, texts: List<FormulaText>, secret: Boolean) = caley.lately.get(latelyKey(texts, secret)) as? Map<FormulaText, Formula>

/** What is wrong with a formula, or that it could not be laid out; null: nothing. */
@Composable internal fun problemOf(formula: Formula) =
    formula.mistake?.let { stringResource(R.string.formula_mistake, it) } ?: if (formula.pieces == null && formula.picture == null) stringResource(R.string.formula_error) else null

/** The pieces a formula is drawn in, a picture being one. */
internal val Formula.parts: List<Part> get() = pieces?.map { Part(it.w, it.up, it.down, it.space, it, null) } ?: listOfNotNull(picture?.let { Part(it.w, it.up, it.down, 0f, null, it) })
@Immutable internal class Part(val w: Float, val up: Float, val down: Float, val space: Float, val piece: Formula.Piece?, val picture: Formula.Picture?)

/** A formula on a line of its own; one too wide scrolls. */
@Composable internal fun FormulaBlock(formula: Formula, text: String) {
    val part = formula.parts.single()
    val em = MaterialTheme.typography.bodyLarge.fontSize
    val color = MaterialTheme.colorScheme.onSurface
    val pen = rememberPen()
    val (width, height) = with(LocalDensity.current) { (em.toPx() * part.w).toDp() to (em.toPx() * (part.up + part.down)).toDp() }
    Box(Modifier.fillMaxWidth().semantics { contentDescription = text }, Alignment.Center) {
        Canvas(Modifier.horizontalScroll(rememberScrollState()).size(width, height)) { pen.draw(this, part, 0f, part.up * em.toPx(), em.toPx(), color) }
    }
}

@Composable internal fun rememberPen(): Pen { val assets = LocalContext.current.applicationContext.assets; return remember(assets) { Pen(assets) } }

/** Draws formulas with their fonts (the app's assets, as Typlet has them). */
internal class Pen(private val assets: AssetManager) {
    private val glyphs = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG or Paint.LINEAR_TEXT_FLAG).apply {
        hinting = Paint.HINTING_OFF
        fontFeatureSettings = "'kern' 0, 'liga' 0, 'clig' 0, 'calt' 0"
    }
    private val shape = Paint(Paint.ANTI_ALIAS_FLAG)
    private val image = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)

    /** With its left end at `x` on the `baseline`, an em `em` pixels large, in `color` where it has none of its own. */
    fun draw(scope: DrawScope, part: Part, x: Float, baseline: Float, em: Float, color: Color) = scope.drawIntoCanvas { on ->
        val canvas = on.nativeCanvas
        canvas.save()
        canvas.translate(x, baseline)
        part.piece?.let { draw(canvas, it, em, color.toArgb()) }
        part.picture?.let { p ->
            pictures.getOrPut(p.png) { Base64.decode(p.png, Base64.DEFAULT).let { BitmapFactory.decodeByteArray(it, 0, it.size) } ?: return@let }.let {
                image.colorFilter = if (p.colored) null else PorterDuffColorFilter(color.toArgb(), PorterDuff.Mode.SRC_IN)
                // (its text is black: on something light in the dark, as a mail with colours of its own)
                if (p.colored && color.luminance() > 0.5f) { shape.look("#ffffff", 0); canvas.drawRoundRect(RectF(-MARGIN * em, -(p.up + MARGIN) * em, (p.w + MARGIN) * em, (p.down + MARGIN) * em), MARGIN * em, MARGIN * em, shape) }
                canvas.drawBitmap(it, null, RectF(-MARGIN * em, -(p.up + MARGIN) * em, (p.w + MARGIN) * em, (p.down + MARGIN) * em), image)
            }
        }
        canvas.restore()
    }

    private val pictures = HashMap<String, Bitmap>()

    private fun draw(canvas: android.graphics.Canvas, piece: Formula.Piece, em: Float, around: Int) {
        for (b in piece.boxes) {
            val r = b.radii?.let { r -> FloatArray(8) { r[it / 2] * em } } ?: FloatArray(8)
            fun outline(inset: Float) = Path().apply { addRoundRect(RectF((b.x + inset) * em, (b.y + inset) * em, (b.x + b.w - inset) * em, (b.y + b.h - inset) * em), FloatArray(8) { maxOf(r[it] - inset * em, 0f) }, Path.Direction.CW) }
            b.fill?.let { shape.look(it, around); canvas.drawPath(outline(0f), shape) }
            if (b.stroke > 0) {
                shape.look(b.color, around)
                shape.style = Paint.Style.STROKE
                shape.strokeWidth = b.stroke * em
                if (b.dashed) shape.pathEffect = DashPathEffect(floatArrayOf(2 * b.stroke * em, 2 * b.stroke * em), 0f)
                canvas.drawPath(outline(b.stroke / 2), shape)
            }
        }
        for (l in piece.lines) {
            shape.look(l.color, around)
            canvas.save()
            canvas.translate(l.x * em, (l.y + l.h / 2) * em)
            if (l.angle != 0f) canvas.rotate(Math.toDegrees(l.angle.toDouble()).toFloat())
            // (a hairline stays one that is seen)
            val half = maxOf(l.h * em, if (l.h < l.w) 1f else 0f) / 2
            if (l.dash == null) canvas.drawRect(0f, -half, l.w * em, half, shape)
            else {
                shape.style = Paint.Style.STROKE
                shape.strokeWidth = 2 * half
                shape.pathEffect = DashPathEffect(FloatArray(l.dash!!.size) { l.dash!![it] * em }, l.phase * em)
                canvas.drawLine(0f, 0f, l.w * em, 0f, shape)
            }
            canvas.restore()
        }
        var end = 0f
        for (g in piece.glyphs) {
            glyphs.typeface = g.font?.let { font -> fonts.getOrPut(font) { Typeface.createFromAsset(assets, "formula/fonts/$font.ttf") } } ?: if (g.bold) Typeface.create(Typeface.SERIF, Typeface.BOLD) else Typeface.SERIF
            glyphs.textSize = g.size * em
            glyphs.color = g.color.color(around)
            val x = g.x?.times(em) ?: end
            canvas.drawText(g.text, x, g.y * em, glyphs)
            end = x + glyphs.measureText(g.text)
        }
    }

    private fun Paint.look(color: String?, around: Int) { style = Paint.Style.FILL; pathEffect = null; this.color = color.color(around) }

    private companion object {
        /** what a picture has around the formula (mathml.ts) */
        const val MARGIN = 0.25f
        val fonts = ConcurrentHashMap<String, Typeface>()

        /** `#rrggbb` or `#rrggbbaa` */
        fun String?.color(around: Int): Int {
            val n = this?.removePrefix("#")?.toLongOrNull(16) ?: return around
            return if (length > 7) ((n and 0xff shl 24) or (n shr 8)).toInt() else (n or 0xff000000).toInt()
        }
    }
}
