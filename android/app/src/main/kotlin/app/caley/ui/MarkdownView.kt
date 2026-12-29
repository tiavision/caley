package app.caley.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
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

/** Markdown as the app shows it: wiki pages, tasks' and events' notes. Links and checkboxes report; images only from the wiki (`image`: what loads one). `secret`: nothing of it goes to the server or stays on the phone. */
@Composable fun MarkdownView(source: String, modifier: Modifier = Modifier, open: (String) -> Unit, tick: ((index: Int, done: Boolean) -> Unit)? = null, image: ((String) -> Any?)? = null, secret: Boolean = false) {
    val doc = remember(source) { Markdown.parse(source) }
    // the checkboxes' places in the page, as Markdown.tick counts them
    val boxes = remember(doc) { HashMap<Node, Int>().also { map -> fun walk(n: Node) { if (n is TaskListItemMarker) map[n] = map.size; children(n).forEach(::walk) }; walk(doc) } }
    Column(modifier, Arrangement.spacedBy(12.dp)) { for (n in children(doc)) Block(n, Show(open, tick, image, boxes, secret)) }
}

private class Show(val open: (String) -> Unit, val tick: ((Int, Boolean) -> Unit)?, val image: ((String) -> Any?)?, val boxes: Map<Node, Int>, val secret: Boolean)

@Composable private fun Block(n: Node, show: Show) {
    when (n) {
        is Heading -> Text(
            inline(n, show), Modifier.padding(top = 8.dp).semantics { heading() },
            style = TextStyle(fontSize = listOf(23, 20, 18, 16, 16, 16)[n.level - 1].sp, lineHeight = listOf(29, 26, 24, 22, 22, 22)[n.level - 1].sp, fontWeight = FontWeight.Bold, color = MaterialTheme.colorScheme.onSurface),
        )
        is Paragraph -> {
            val images = children(n).filterIsInstance<Image>()
            if (children(n).any { it !is Image && !(it is Text && it.literal.isBlank()) && it !is SoftLineBreak }) Text(inline(n, show), style = MaterialTheme.typography.bodyLarge)
            for (i in images) show.image?.invoke(i.destination)?.let { url -> AsyncImage(url, Markdown.plain(i).ifEmpty { null }, Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)), contentScale = ContentScale.FillWidth) }
        }
        is BulletList, is OrderedList -> Column(verticalArrangement = Arrangement.spacedBy(if (n.isTight) 4.dp else 10.dp)) {
            children(n).forEachIndexed { i, item -> Item(item, if (n is OrderedList) "${(n.markerStartNumber ?: 1) + i}." else "•", show) }
        }
        is BlockQuote -> {
            val line = MaterialTheme.colorScheme.outlineVariant
            Column(Modifier.drawBehind { drawRect(line, size = Size(3.dp.toPx(), size.height)) }.padding(start = 14.dp), Arrangement.spacedBy(10.dp)) { children(n).forEach { Block(it, show) } }
        }
        is FencedCodeBlock -> n.info.orEmpty().trim().substringBefore(' ').lowercase().let { lang -> if (lang in DIAGRAMS && !(show.secret && lang == "d2")) Diagram(n.literal, lang, show.secret) else CodeBlock(n.literal) }
        is IndentedCodeBlock -> CodeBlock(n.literal)
        is ThematicBreak -> HorizontalDivider(Modifier.padding(vertical = 6.dp))
        is TableBlock -> Table(n, show)
        is LinkReferenceDefinition -> {}
        else -> Text(Markdown.plain(n), style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable private fun Item(item: Node, mark: String, show: Show) {
    val marker = item.firstChild as? TaskListItemMarker ?: item.firstChild?.firstChild as? TaskListItemMarker
    Row(Modifier.fillMaxWidth()) {
        if (marker != null) {
            val index = show.boxes[marker]
            Checkbox(marker.isChecked, show.tick?.let { t -> { on -> index?.let { t(it, on) } } }, Modifier.width(40.dp).height(28.dp))
        } else Text(mark, Modifier.widthIn(min = 24.dp).padding(end = 8.dp), style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.weight(1f).padding(top = if (marker != null) 2.dp else 0.dp), Arrangement.spacedBy(6.dp)) { children(item).filter { it !is TaskListItemMarker }.forEach { Block(it, show) } }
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
                for (c in children(row).filterIsInstance<TableCell>()) Text(
                    inline(c, show), Modifier.width(width).fillMaxHeight().background(if (c.isHeader) MaterialTheme.colorScheme.surfaceVariant else MaterialTheme.colorScheme.background).padding(10.dp),
                    style = MaterialTheme.typography.bodyMedium, fontWeight = if (c.isHeader) FontWeight.SemiBold else FontWeight.Normal,
                )
            }
        }
    }
}

@Composable private fun linkStyles() = TextLinkStyles(SpanStyle(color = MaterialTheme.colorScheme.primary, textDecoration = TextDecoration.Underline))

@Composable private fun inline(n: Node, show: Show): AnnotatedString {
    val links = linkStyles()
    val code = SpanStyle(fontFamily = FontFamily.Monospace, fontSize = 14.sp, background = MaterialTheme.colorScheme.surfaceVariant)
    return buildAnnotatedString {
        fun add(n: Node) {
            fun inner() = children(n).forEach(::add)
            when (n) {
                is StrongEmphasis -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { inner() }
                is Emphasis -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { inner() }
                is Strikethrough -> withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { inner() }
                is Code -> withStyle(code) { append(n.literal) }
                is Link -> withLink(LinkAnnotation.Clickable(n.destination, links) { show.open(n.destination) }) { inner() }
                // (shown below the paragraph)
                is Image, is TaskListItemMarker -> {}
                is HtmlInline -> if (Regex("(?i)<br\\s*/?>").matches(n.literal)) append('\n') else append(n.literal)
                is SoftLineBreak -> append(' ')
                is HardLineBreak -> append('\n')
                else -> if (n.firstChild != null) inner() else append(Markdown.plain(n))
            }
        }
        children(n).forEach(::add)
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
