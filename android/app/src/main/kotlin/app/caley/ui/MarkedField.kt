package app.caley.ui

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp

/**
 * A text field some of whose words are marked, as buttons are: a touch on one is `touched`'s and does not move the cursor.
 * A screen reader has them as actions, named by `action`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable fun MarkedField(value: String, label: Int, marks: List<IntRange>, touched: (IntRange) -> Unit, action: (IntRange) -> String, change: (String) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val source = remember { MutableInteractionSource() }
    // (the text laid out may be the one before this)
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val now by rememberUpdatedState(marks)
    val touch by rememberUpdatedState(touched)
    val look = VisualTransformation { t ->
        TransformedText(AnnotatedString(t.text, marks.filter { it.last < t.length }.map { AnnotatedString.Range(SpanStyle(colors.onPrimaryContainer), it.first, it.last + 1) }), OffsetMapping.Identity)
    }
    BasicTextField(
        value, change, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 16.dp).semantics { customActions = marks.map { m -> CustomAccessibilityAction(action(m)) { touched(m); true } } },
        textStyle = LocalTextStyle.current.copy(color = colors.onSurface), cursorBrush = SolidColor(colors.primary), interactionSource = source,
        keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences), visualTransformation = look, onTextLayout = { layout = it },
        decorationBox = { field ->
            OutlinedTextFieldDefaults.DecorationBox(
                value, {
                    Box(
                        Modifier.fillMaxWidth()
                            .pointerInput(Unit) {
                                awaitEachGesture {
                                    val down = awaitFirstDown(requireUnconsumed = false)
                                    val at = layout?.let { l -> now.firstOrNull { m -> l.boxes(m).any { it.inflate(6.dp.toPx()).contains(down.position) } } } ?: return@awaitEachGesture
                                    // a tap only: a held finger selects, a moving one scrolls
                                    while (true) {
                                        val e = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                                        if (e.isConsumed || (e.position - down.position).getDistance() > viewConfiguration.touchSlop || e.uptimeMillis - down.uptimeMillis > viewConfiguration.longPressTimeoutMillis) break
                                        if (!e.pressed) { e.consume(); touch(at); break }
                                    }
                                }
                            }
                            .drawBehind {
                                val l = layout ?: return@drawBehind
                                for (m in marks) for (b in l.boxes(m)) b.inflate(2.dp.toPx()).let { drawRoundRect(colors.primaryContainer, it.topLeft, it.size, CornerRadius(6.dp.toPx())) }
                            },
                    ) { field() }
                },
                enabled = true, singleLine = false, visualTransformation = look, interactionSource = source, label = { Text(stringResource(label)) },
            )
        },
    )
}

/** where a part of the text is, line by line */
private fun TextLayoutResult.boxes(part: IntRange): List<Rect> = part.filter { it < layoutInput.text.length }.groupBy { getLineForOffset(it) }.map { (_, on) ->
    val all = on.map(::getBoundingBox)
    Rect(Offset(all.minOf { it.left }, all.minOf { it.top }), Offset(all.maxOf { it.right }, all.maxOf { it.bottom }))
}
