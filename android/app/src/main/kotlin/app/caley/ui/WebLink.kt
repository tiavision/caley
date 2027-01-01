package app.caley.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.core.LinkText

/** Shows the links of a text as links: their words, without the Markdown around them ([LinkText]). */
@Composable fun linksShown(): VisualTransformation {
    val color = MaterialTheme.colorScheme.primary
    return remember(color) {
        VisualTransformation { t ->
            val s = LinkText.shown(t.text)
            val look = SpanStyle(color, textDecoration = TextDecoration.Underline)
            TransformedText(AnnotatedString(s.text, s.links.map { AnnotatedString.Range(look, it.first, it.last + 1) }), object : OffsetMapping {
                override fun originalToTransformed(offset: Int) = s.toShown(offset)
                override fun transformedToOriginal(offset: Int) = s.toSource(offset)
            })
        }
    }
}

/** What an edit of a text shown with [linksShown] comes to. */
fun withLinks(old: TextFieldValue, new: TextFieldValue): TextFieldValue {
    LinkText.edited(old.text, old.selection.min, old.selection.max, new.text, new.selection.max)?.let { return TextFieldValue(it.text, TextRange(it.cursor)) }
    if (!new.selection.collapsed) return new
    val at = LinkText.place(new.text, new.selection.start, old.selection.max)
    return if (at == new.selection.start) new else new.copy(selection = TextRange(at))
}

/** Where the link leads that the cursor is at; a tap changes it. */
@Composable fun LinkLine(link: LinkText.Link, edit: () -> Unit) = Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
    Row(Modifier.fillMaxWidth().clickable(onClick = edit).heightIn(min = 44.dp).padding(horizontal = 18.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Icon(Icons.Link, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(link.url, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(stringResource(R.string.edit), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
    }
}

/** Makes what is selected in `value` a link, or changes the one the cursor is at. */
@Composable fun WebLinkSheet(value: TextFieldValue, close: () -> Unit, done: (TextFieldValue) -> Unit) {
    // (as it was opened: others may write in a wiki page meanwhile, then the link goes where the cursor is)
    val link = remember { LinkText.at(value.text, value.selection.min, value.selection.max) }
    val chosen = remember { value.text.substring(value.selection.min, value.selection.max) }
    val isAddress = link == null && LinkText.isAddress(chosen.trim())
    val said = remember { link?.words ?: if (isAddress) "" else chosen.replace(Regex("\\s+"), " ").trim() }
    var words by remember { mutableStateOf(said) }
    val given = remember { link?.url?.replace(Regex("^(mailto|tel):", RegexOption.IGNORE_CASE), "")?.let { if (LinkText.address(it) == link.url) it else link.url } ?: if (isAddress) chosen.trim() else "" }
    var typed by remember { mutableStateOf(given) }
    var wrong by remember { mutableStateOf(false) }
    fun put(text: String) {
        val now = link?.let { l -> LinkText.find(value.text).filter { it.source == l.source && it.url == l.url }.minByOrNull { kotlin.math.abs(it.start - l.start) } }
        val (from, to) = if (now != null) now.start to now.end else value.selection.min to value.selection.max
        done(TextFieldValue(value.text.replaceRange(from, to, text), TextRange(from + text.length)))
    }
    fun save() {
        val url = LinkText.address(typed)
        if (url == null) wrong = true else put(LinkText.markdown(words, url, (link?.source ?: chosen.trim()).takeIf { words == said && it.isNotEmpty() && !isAddress }))
    }
    val focus = remember { FocusRequester() }
    // (what is missing first)
    val start = remember { if (words.isEmpty() && typed.isNotEmpty()) 0 else 1 }
    Sheet(stringResource(R.string.link), close = close, stays = true, unsaved = words != said || typed != given) {
        val wide = Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 8.dp)
        OutlinedTextField(
            typed, { typed = it; wrong = false }, if (start == 1) wide.focusRequester(focus) else wide, label = { Text(stringResource(R.string.link_address)) }, singleLine = true, isError = wrong,
            supportingText = if (wrong) ({ Text(stringResource(R.string.link_no_address)) }) else null, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next, autoCorrectEnabled = false),
        )
        OutlinedTextField(
            words, { words = it }, if (start == 0) wide.focusRequester(focus) else wide, label = { Text(stringResource(R.string.link_words)) }, singleLine = true,
            placeholder = { Text(typed.trim(), maxLines = 1, overflow = TextOverflow.Ellipsis) }, keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences, imeAction = ImeAction.Done), keyboardActions = KeyboardActions(onDone = { save() }),
        )
        SheetButton(stringResource(R.string.save), typed.isNotBlank()) { save() }
        if (link != null) SheetOption(Icons.Close, stringResource(R.string.link_off)) { put(link.source) }
        LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    }
}
