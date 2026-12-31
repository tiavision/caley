package app.caley.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.ParagraphStyle
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.caley.core.Markdown
import app.caley.core.Markdown.children
import coil3.compose.AsyncImage
import org.commonmark.ext.gfm.strikethrough.Strikethrough
import org.commonmark.ext.gfm.tables.TableBlock
import org.commonmark.ext.gfm.tables.TableCell
import org.commonmark.ext.gfm.tables.TableRow
import org.commonmark.ext.task.list.items.TaskListItemMarker
import org.commonmark.node.*

/** Markdown as the app shows it: wiki pages, tasks' and events' notes. Links and checkboxes report; images only from the wiki (`image`: what loads one). `secret`: nothing of it goes to the server or stays on the phone. `formulas`: whether it may have some, as a wiki page. `size`: how large the file is that a link leads to, shown after it. */
@Composable fun MarkdownView(source: String, modifier: Modifier = Modifier, open: (String) -> Unit, tick: ((index: Int, done: Boolean) -> Unit)? = null, image: ((String) -> Any?)? = null, secret: Boolean = false, formulas: Boolean = false, size: (link: String) -> String? = { null }) {
    val doc = remember(source, formulas) { if (formulas) Markdown.parsePage(source) else Markdown.parse(source) }
    val laid = pageFormulas(remember(doc) { if (formulas) Markdown.formulas(doc) else emptyList() }, secret)
    // the checkboxes' places in the page, as Markdown.tick counts them
    val boxes = remember(doc) { HashMap<Node, Int>().also { map -> fun walk(n: Node) { if (n is TaskListItemMarker) map[n] = map.size; children(n).forEach(::walk) }; walk(doc) } }
    Column(modifier, Arrangement.spacedBy(12.dp)) { for (n in children(doc)) Block(n, Show(open, tick, image, boxes, secret, size, if (formulas) laid else null)) }
}

private class Show(val open: (String) -> Unit, val tick: ((Int, Boolean) -> Unit)?, val image: ((String) -> Any?)?, val boxes: Map<Node, Int>, val secret: Boolean, val size: (String) -> String?, /** null: a text without any */ val formulas: PageFormulas?)

@Composable private fun Block(n: Node, show: Show) {
    when (n) {
        is Heading -> Words(
            n, show, Modifier.padding(top = 8.dp).semantics { heading() },
            style = TextStyle(fontSize = listOf(23, 20, 18, 16, 16, 16)[n.level - 1].sp, lineHeight = listOf(29, 26, 24, 22, 22, 22)[n.level - 1].sp, fontWeight = FontWeight.Bold, color = MaterialTheme.colorScheme.onSurface),
        )
        is Paragraph -> {
            val images = children(n).filterIsInstance<Image>()
            if (children(n).any { it !is Image && !(it is Text && it.literal.isBlank()) && it !is SoftLineBreak }) Words(n, show, style = MaterialTheme.typography.bodyLarge)
            for (i in images) show.image?.invoke(i.destination)?.let { url ->
                val (says, width) = Markdown.picture(Markdown.plain(i))
                AsyncImage(url, says.ifEmpty { null }, (if (width == null) Modifier else Modifier.widthIn(max = width.dp)).fillMaxWidth().clip(RoundedCornerShape(14.dp)), contentScale = ContentScale.FillWidth)
            }
        }
        is BulletList, is OrderedList -> Column(verticalArrangement = Arrangement.spacedBy(if (n.isTight) 4.dp else 10.dp)) {
            children(n).forEachIndexed { i, item -> Item(item, if (n is OrderedList) "${(n.markerStartNumber ?: 1) + i}." else "•", show) }
        }
        is BlockQuote -> {
            val line = MaterialTheme.colorScheme.outlineVariant
            Column(Modifier.drawBehind { drawRect(line, size = Size(3.dp.toPx(), size.height)) }.padding(start = 14.dp), Arrangement.spacedBy(10.dp)) { children(n).forEach { Block(it, show) } }
        }
        is FencedCodeBlock -> if (show.formulas != null && Markdown.isFormula(n)) FormulaIn(n.literal.trimEnd('\n'), show.formulas) else Markdown.language(n).let { lang -> if (lang in DIAGRAMS && !(show.secret && lang == "d2")) Diagram(n.literal, lang, show.secret) else CodeBlock(n.literal) }
        is IndentedCodeBlock -> CodeBlock(n.literal)
        is ThematicBreak -> HorizontalDivider(Modifier.padding(vertical = 6.dp))
        is TableBlock -> Table(n, show)
        is LinkReferenceDefinition -> {}
        else -> Text(Markdown.plain(n), style = MaterialTheme.typography.bodyLarge)
    }
}

/** A formula on a line of its own; what is wrong with it below its text. Until it is laid out its text holds the place unseen. */
@Composable private fun FormulaIn(text: String, formulas: PageFormulas) {
    val formula = formulas.of(text, block = true) ?: return Text(text, Modifier.alpha(0f), style = MaterialTheme.typography.bodyLarge)
    val problem = problemOf(formula) ?: return FormulaBlock(formula, text)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) { CodeBlock(text); Problem(problem) }
}

@Composable private fun Item(item: Node, mark: String, show: Show) {
    val marker = item.firstChild as? TaskListItemMarker ?: item.firstChild?.firstChild as? TaskListItemMarker
    Row(Modifier.fillMaxWidth()) {
        if (marker != null) {
            val index = show.boxes[marker]
            Checkbox(marker.isChecked, show.tick?.let { t -> { on -> index?.let { t(it, on) } } }, Modifier.width(40.dp).height(28.dp))
        } else Text(mark, Modifier.widthIn(min = 24.dp).padding(end = 8.dp).alignByBaseline(), style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.weight(1f).then(if (marker == null) Modifier.alignByBaseline() else Modifier).padding(top = if (marker != null) 2.dp else 0.dp), Arrangement.spacedBy(6.dp)) { children(item).filter { it !is TaskListItemMarker }.forEach { Block(it, show) } }
    }
}

@Composable internal fun CodeBlock(text: String) = Text(
    text.trimEnd('\n'), Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceVariant).horizontalScroll(rememberScrollState()).padding(14.dp),
    style = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 13.sp, lineHeight = 19.sp, color = MaterialTheme.colorScheme.onSurface), softWrap = false,
)

@Composable private fun Table(table: TableBlock, show: Show) {
    val rows = children(table).flatMap { children(it) }.filterIsInstance<TableRow>()
    val columns = rows.maxOfOrNull { children(it).size } ?: 0
    // as wide as it needs, scrolling beside the page's own scrolling
    val width = if (columns <= 2) 170.dp else 140.dp
    Column(Modifier.horizontalScroll(rememberScrollState()).border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(12.dp)).clip(RoundedCornerShape(12.dp))) {
        rows.forEachIndexed { i, row ->
            if (i > 0) HorizontalDivider(Modifier.width(width * columns))
            Row(Modifier.height(IntrinsicSize.Min)) {
                for (c in children(row).filterIsInstance<TableCell>()) Words(
                    c, show, Modifier.width(width).fillMaxHeight().background(if (c.isHeader) MaterialTheme.colorScheme.surfaceVariant else MaterialTheme.colorScheme.background).padding(10.dp),
                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = if (c.isHeader) FontWeight.SemiBold else FontWeight.Normal), width = width - 20.dp,
                )
            }
        }
    }
}

@Composable private fun linkStyles() = TextLinkStyles(SpanStyle(color = MaterialTheme.colorScheme.primary, textDecoration = TextDecoration.Underline))

/** The place kept in a line, at `at` in the text, for a piece of a formula, which is drawn there on the line's baseline. */
private class Place(val at: Int, val length: Int, val part: Part, /** its em in pixels */ val em: Float, val color: Color)

/** The words of a block, with the formulas among them. `width`: what they have, where only the caller may know it (a table's cell). */
@Composable private fun Words(n: Node, show: Show, modifier: Modifier = Modifier, style: TextStyle, width: Dp? = null) {
    val formulas = remember(n, show.formulas != null) { show.formulas != null && Markdown.formulas(n).isNotEmpty() }
    if (!formulas) Text(inline(n, show, style.fontSize, mutableListOf()), modifier, style = style)
    else if (width != null) Lines(n, show, modifier, style, width)
    else BoxWithConstraints(modifier) { Lines(n, show, Modifier, style, maxWidth) }
}

/**
 * Words with formulas in lines `width` wide: a line breaks between a formula's pieces, and one is as high as those in it
 * need. Compose gives all lines of a paragraph the same height, so once it is known where they break, each is one of its own.
 */
@Composable private fun Lines(n: Node, show: Show, modifier: Modifier, style: TextStyle, width: Dp) {
    val density = LocalDensity.current
    val places = mutableListOf<Place>()
    val text = inline(n, show, style.fontSize, places, width)
    if (places.isEmpty()) return Text(text, modifier, style = style)
    val pen = rememberPen()
    val measurer = rememberTextMeasurer()
    // (the middle of the text over its baseline, about which Compose centers a place: it reaches as far to both sides)
    val middle = remember { android.graphics.Paint().apply { textSize = 100f }.fontMetrics.let { -(it.ascent + it.descent) / 200 } }
    // (in pixels, and those as sp: large type is not scaled evenly)
    val kept = with(density) { places.map { p ->
        Placeholder((p.em * (p.part.w + p.part.space).coerceAtLeast(0.01f)).toSp(), (p.em * 2 * maxOf(p.part.up - middle, p.part.down + middle, 0.1f)).toSp(), PlaceholderVerticalAlign.TextCenter)
    } }
    val merged = LocalTextStyle.current.merge(style)
    val apart = remember(text, kept, merged, width, density) {
        val free = measurer.measure(
            text, merged.copy(lineHeight = TextUnit.Unspecified), constraints = Constraints(maxWidth = with(density) { width.roundToPx() }),
            placeholders = places.zip(kept) { p, k -> AnnotatedString.Range(k, p.at, p.at + p.length) },
        )
        val whole = LineHeightStyle(LineHeightStyle.Alignment.Proportional, LineHeightStyle.Trim.None)
        with(density) { List(free.lineCount) { l ->
            AnnotatedString.Range(ParagraphStyle(lineHeight = maxOf(free.getLineBottom(l) - free.getLineTop(l), style.lineHeight.toPx()).toSp(), lineHeightStyle = whole), free.getLineStart(l), free.getLineEnd(l))
        } }
    }
    // (a line that was broken off is one of its own now, and needs no break in it)
    val lines = inline(n, show, style.fontSize, mutableListOf(), width, lineBreak = ' ')
    val laid = remember { mutableStateOf<TextLayoutResult?>(null) }
    Text(
        remember(lines, apart) { AnnotatedString.Builder(lines).apply { for (l in apart) if (l.start < l.end) addStyle(l.item, l.start, l.end) }.toAnnotatedString() },
        modifier.drawBehind {
            val layout = laid.value ?: return@drawBehind
            for ((at, p) in layout.placeholderRects.zip(places)) if (at != null) pen.draw(this, p.part, at.left, layout.getLineBaseline(layout.getLineForOffset(p.at)), p.em, p.color)
        },
        style = style, inlineContent = kept.withIndex().associate { (i, k) -> "formula$i" to InlineTextContent(k) {} }, onTextLayout = { laid.value = it },
    )
}

@Composable private fun inline(n: Node, show: Show, size: TextUnit, places: MutableList<Place>, room: Dp = 0.dp, lineBreak: Char = '\n'): AnnotatedString {
    val links = linkStyles()
    val code = SpanStyle(fontFamily = FontFamily.Monospace, fontSize = 14.sp, background = MaterialTheme.colorScheme.surfaceVariant)
    val around = LocalContentColor.current
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    val (linked, wrong) = MaterialTheme.colorScheme.run { primary to error }
    val (width, em) = with(LocalDensity.current) { room.toPx() to size.toPx() }
    val problems = HashMap<Node, String?>()
    if (show.formulas != null) {
        @Composable fun look(n: Node) { if (n is Markdown.InlineFormula) problems[n] = show.formulas.of(n.text, block = false)?.let { problemOf(it) }; for (c in children(n)) look(c) }
        look(n)
    }
    return buildAnnotatedString {
        fun formula(n: Markdown.InlineFormula, color: Color) {
            val formula = show.formulas?.of(n.text, block = false) ?: return withStyle(SpanStyle(color = Color.Transparent)) { append(n.text) }
            problems[n]?.let { p -> withStyle(code) { append(n.text) }; withStyle(SpanStyle(color = wrong, fontSize = 13.sp)) { append(" $p") }; return }
            formula.parts.forEachIndexed { i, part ->
                // what is copied, and read out
                val says = if (i == 0) n.text.ifBlank { "\u200B" } else "\u200B"
                val id = "formula${places.size}"
                // (one wider than the line is drawn smaller)
                places += Place(length, says.length, part, minOf(em, width / maxOf(part.w, 0.01f)), color)
                appendInlineContent(id, says)
            }
        }
        fun add(n: Node, color: Color = around) {
            fun inner(of: Color = color) = children(n).forEach { add(it, of) }
            when (n) {
                is StrongEmphasis -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { inner() }
                is Emphasis -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { inner() }
                is Strikethrough -> withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { inner() }
                is Code -> withStyle(code) { append(n.literal) }
                is Link -> withLink(LinkAnnotation.Clickable(n.destination, links) { show.open(n.destination) }) { inner(linked); show.size(n.destination)?.let { withStyle(SpanStyle(color = quiet, fontSize = 13.sp, textDecoration = TextDecoration.None)) { append("\u00A0$it") } }; Unit }
                is Markdown.InlineFormula -> formula(n, color)
                // (shown below the paragraph)
                is Image, is TaskListItemMarker -> {}
                is HtmlInline -> if (Regex("(?i)<br\\s*/?>").matches(n.literal)) append(lineBreak) else append(n.literal)
                is SoftLineBreak -> append(' ')
                is HardLineBreak -> append(lineBreak)
                else -> if (n.firstChild != null) inner() else append(Markdown.plain(n))
            }
        }
        children(n).forEach { add(it) }
    }
}

private val address = Regex("https?://[^\\s<>\"]+[^\\s<>\".,;:!?)\\]}'»]|[\\w.+-]+@[\\w-]+(?:\\.[\\w-]+)+")

/** Plain text (a mail without HTML) with its addresses as links. */
@Composable fun LinkedText(text: String, open: (String) -> Unit) {
    val links = linkStyles()
    Text(remember(text, links) {
        buildAnnotatedString {
            var from = 0
            for (m in address.findAll(text)) {
                append(text, from, m.range.first)
                val url = if (m.value.startsWith("http")) m.value else "mailto:${m.value}"
                withLink(LinkAnnotation.Clickable(url, links) { open(url) }) { append(m.value) }
                from = m.range.last + 1
            }
            append(text, from, text.length)
        }
    }, style = MaterialTheme.typography.bodyLarge)
}
