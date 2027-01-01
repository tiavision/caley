package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.SheetValue
import androidx.compose.material3.TextButton
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.animation.core.animateDpAsState
import android.text.format.DateFormat
import android.text.format.DateUtils
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasurePolicy
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.layout.IntrinsicMeasurable
import androidx.compose.ui.layout.IntrinsicMeasureScope
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.caley.R
import app.caley.core.Contact
import app.caley.core.PageMark
import app.caley.core.hue
import app.caley.core.initials
import coil3.compose.AsyncImage
import kotlinx.coroutines.launch
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Date
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToInt

// ── Bars ─────────────────────────────────────────────────────────────────────

@Composable fun TopBar(
    title: String, back: (() -> Unit)? = null, big: Boolean = back == null, closes: Boolean = false,
    titleTap: (() -> Unit)? = null, actions: @Composable RowScope.() -> Unit = {},
) = Row(Modifier.fillMaxWidth().statusBarsPadding().heightIn(min = 60.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
    if (back != null) IconButton(back) { Icon(if (closes) Icons.Close else Icons.Back, stringResource(if (closes) R.string.close else R.string.back)) }
    Row(
        Modifier.weight(1f).heightIn(min = 48.dp).clip(RoundedCornerShape(16.dp))
            .then(if (titleTap != null) Modifier.clickable(role = Role.Button, onClick = titleTap) else Modifier).padding(start = if (back == null) 14.dp else 6.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            title, Modifier.weight(1f, fill = false).semantics { heading() }, maxLines = 1, overflow = TextOverflow.Ellipsis,
            style = if (big) MaterialTheme.typography.headlineMedium else MaterialTheme.typography.titleSmall,
            color = if (big) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (titleTap != null) Icon(Icons.Down, null, Modifier.padding(start = 6.dp).size(20.dp))
    }
    actions()
}

@Composable fun Act(icon: ImageVector, label: String, enabled: Boolean = true, onClick: () -> Unit) = IconButton(onClick, enabled = enabled) { Icon(icon, label) }

/**
 * The actions of what is open, in reach of the thumb. Every one of them is there whatever the width, the language and the
 * size of the type: labels stand beside the icons, the first ones first, only where there is room left for the others.
 */
@Composable fun ActionBar(modifier: Modifier = Modifier, content: @Composable () -> Unit) = Surface(
    modifier.navigationBarsPadding().padding(horizontal = 8.dp).padding(bottom = 16.dp), shape = RoundedCornerShape(32.dp),
    color = MaterialTheme.colorScheme.surfaceContainerHigh, shadowElevation = 6.dp,
) {
    Layout(content, Modifier.padding(6.dp)) { buttons, limits ->
        val gap = 4.dp.roundToPx()
        val least = buttons.map { it.minIntrinsicWidth(Constraints.Infinity) }
        var room = limits.maxWidth - least.sum() - gap * (buttons.size - 1)
        val placed = buttons.mapIndexed { i, b ->
            val more = b.maxIntrinsicWidth(Constraints.Infinity) - least[i]
            val width = if (more <= room) least[i] + more else least[i]
            room -= width - least[i]
            b.measure(Constraints(minWidth = width, maxWidth = width, maxHeight = limits.maxHeight))
        }
        val height = placed.maxOfOrNull { it.height } ?: 0
        layout(placed.sumOf { it.width } + gap * (placed.size - 1).coerceAtLeast(0), height) {
            var x = 0
            for (p in placed) { p.placeRelative(x, (height - p.height) / 2); x += p.width + gap }
        }
    }
}

/** An action in the bar: its icon, and with [text] its label where the bar has room for it. */
@Composable fun BarButton(icon: ImageVector, label: String, main: Boolean = false, text: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) = Surface(
    onClick, Modifier.semantics { contentDescription = label }, enabled = enabled, shape = CircleShape,
    color = if (main) MaterialTheme.colorScheme.primary.copy(alpha = if (enabled) 1f else .5f) else Color.Transparent,
    contentColor = if (main) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface,
) {
    Layout({
        Icon(icon, null, Modifier.size(22.dp))
        if (text) Text(label, style = MaterialTheme.typography.labelLarge, maxLines = 1, softWrap = false)
    }, measurePolicy = LabelWhereItFits)
}

private object LabelWhereItFits : MeasurePolicy {
    private fun Density.around() = 44.dp.roundToPx()
    private fun Density.side() = 52.dp.roundToPx()

    override fun MeasureScope.measure(measurables: List<Measurable>, constraints: Constraints): MeasureResult {
        val icon = measurables[0].measure(Constraints())
        val words = measurables.getOrNull(1)?.measure(Constraints())
        val whole = if (words == null) side() else icon.width + words.width + around()
        val label = words?.takeIf { whole <= constraints.maxWidth }
        val width = (if (label == null) side() else whole).coerceIn(constraints.minWidth, constraints.maxWidth)
        val height = maxOf(side(), icon.height, label?.height ?: 0)
        return layout(width, height) {
            val start = if (label == null) (width - icon.width) / 2 else 18.dp.roundToPx()
            icon.placeRelative(start, (height - icon.height) / 2)
            label?.placeRelative(start + icon.width + 8.dp.roundToPx(), (height - label.height) / 2)
        }
    }

    override fun IntrinsicMeasureScope.minIntrinsicWidth(measurables: List<IntrinsicMeasurable>, height: Int) = side()
    override fun IntrinsicMeasureScope.maxIntrinsicWidth(measurables: List<IntrinsicMeasurable>, height: Int) =
        if (measurables.size == 1) side() else measurables.sumOf { it.maxIntrinsicWidth(Constraints.Infinity) } + around()
}

/** A notice with its Undo is at the bottom: what floats there makes room. */
val LocalNotice = compositionLocalOf { false }

/** The one thing to make on a screen. */
@Composable fun Fab(icon: ImageVector, text: String, label: String, modifier: Modifier = Modifier, expanded: Boolean = true, act: () -> Unit) {
    val below by animateDpAsState(if (LocalNotice.current) 60.dp else 0.dp)
    ExtendedFloatingActionButton(
        text = { Text(text) }, icon = { Icon(icon, label, Modifier.size(22.dp)) }, onClick = act, modifier = modifier.padding(bottom = below).padding(16.dp), expanded = expanded,
        containerColor = MaterialTheme.colorScheme.primary, contentColor = MaterialTheme.colorScheme.onPrimary,
    )
}

// ── Rows ─────────────────────────────────────────────────────────────────────

@Composable fun Head(label: String, note: String = "") = Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, top = 18.dp, bottom = 8.dp), Arrangement.SpaceBetween, Alignment.Bottom) {
    Text(label, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
    if (note.isNotEmpty()) Text(note, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable fun IconTile(icon: ImageVector, size: Dp = 40.dp) = Box(Modifier.size(size).background(MaterialTheme.colorScheme.primaryContainer, RoundedCornerShape(size * .35f)), Alignment.Center) {
    Icon(icon, null, Modifier.size(size / 2), tint = MaterialTheme.colorScheme.onPrimaryContainer)
}

/** A wiki page's own mark ([PageMark]): its emoji, an icon for what it is about, or its first letter. */
@Composable fun PageTile(mark: PageMark, size: Dp = 40.dp) {
    val icon = mark.icon
    if (icon != null) return IconTile(Icons.drawn(icon.path), size)
    val sign = mark.emoji ?: mark.letter ?: return IconTile(Icons.Wiki, size)
    Box(Modifier.size(size).background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(size * .35f)).clearAndSetSemantics {}, Alignment.Center) {
        // (as large as the tile has room for, whatever size the phone's text has)
        val high = with(LocalDensity.current) { (size * if (mark.emoji != null) .52f else .43f).toSp() }
        Text(sign, fontSize = high, lineHeight = high * 1.2f, maxLines = 1, softWrap = false, fontWeight = FontWeight.SemiBold, color = if (mark.emoji != null) Color.Black else MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** A wiki page among others, with its mark. */
@Composable fun PageRow(title: String, sub: String = "", onClick: () -> Unit) {
    val mark = remember(title) { PageMark.of(title) }
    LinkRow({ PageTile(mark) }, mark.title, sub, onClick = onClick)
}

/** Something in Caley, the same wherever it is listed. */
@Composable fun LinkRow(icon: ImageVector, title: String, sub: String = "", modifier: Modifier = Modifier, enabled: Boolean = true, trailing: (@Composable () -> Unit)? = null, onClick: () -> Unit) =
    LinkRow({ IconTile(icon) }, title, sub, modifier, enabled, trailing, onClick)

@Composable private fun LinkRow(tile: @Composable () -> Unit, title: String, sub: String = "", modifier: Modifier = Modifier, enabled: Boolean = true, trailing: (@Composable () -> Unit)? = null, onClick: () -> Unit) = Row(
    modifier.fillMaxWidth().clickable(enabled, onClick = onClick).heightIn(min = 60.dp).padding(horizontal = 18.dp, vertical = 8.dp),
    Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
) {
    tile()
    Column(Modifier.weight(1f)) {
        Text(title, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (sub.isNotEmpty()) Text(sub, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
    trailing?.invoke()
}

@Composable fun PersonRow(name: String, sub: String, contact: Contact?, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 64.dp).padding(horizontal = 18.dp, vertical = 8.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
) {
    Avatar(name, contact)
    Column(Modifier.weight(1f)) {
        Text(name, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (sub.isNotEmpty()) Text(sub, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable fun Avatar(name: String, contact: Contact?, size: Dp = 48.dp) {
    val caley = LocalCaley.current
    val shape = if (contact?.company == true) RoundedCornerShape(size * .3f) else CircleShape
    Box(Modifier.size(size).clip(shape).background(hues[hue(name)]), Alignment.Center) {
        Text(initials(name), color = Color.White, fontSize = (size.value * .36f).sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clearAndSetSemantics {})
        if (contact?.hasPhoto == true) AsyncImage(remember(contact.key, contact.photoRev) { runCatching { caley.repo.photoUrl(contact).toString() }.getOrNull() }, null, Modifier.size(size), contentScale = ContentScale.Crop)
    }
}

@Composable fun Empty(text: String) = Text(text, Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 36.dp), textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge)

@Composable fun Note(icon: ImageVector, text: String, warn: Boolean = false, action: Pair<String, () -> Unit>? = null) = Surface(
    Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 5.dp), shape = RoundedCornerShape(18.dp),
    color = if (warn) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.surfaceVariant,
    contentColor = if (warn) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onSurface,
) {
    Row(Modifier.padding(start = 14.dp, end = 6.dp).heightIn(min = 48.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Icon(icon, null, Modifier.size(19.dp))
        // (a long label stands below the text instead of taking its room)
        val below = action != null && action.first.length > 14
        Column(Modifier.weight(1f)) {
            Text(text, Modifier.padding(top = 10.dp, bottom = if (below) 0.dp else 10.dp, end = if (below) 8.dp else 0.dp), style = MaterialTheme.typography.bodyMedium)
            if (below) androidx.compose.material3.TextButton(action.second, Modifier.align(Alignment.End)) { Text(action.first) }
        }
        if (!below) action?.let { (label, act) -> androidx.compose.material3.TextButton(act) { Text(label) } }
    }
}

/** A round checkbox in a list's colour. */
@Composable fun Ring(done: Boolean, color: Color, label: String, enabled: Boolean = true, onClick: () -> Unit) = Box(
    Modifier.size(width = 58.dp, height = 56.dp).clickable(enabled, role = Role.Checkbox, onClick = onClick).semantics { contentDescription = label }, Alignment.Center,
) {
    Surface(Modifier.size(24.dp), CircleShape, color = if (done) color else Color.Transparent, border = BorderStroke(2.dp, color.copy(alpha = if (enabled) 1f else .5f))) {
        if (done) Icon(Icons.Check, null, Modifier.padding(4.dp), tint = Color.White)
    }
}

// ── Swiping a row ────────────────────────────────────────────────────────────

class SwipeAction(val icon: ImageVector, val label: String, val color: Color, /** the row leaves the list */ val leaves: Boolean = true, val act: () -> Unit)

private val THRESHOLD = 84.dp

/** A row that is swiped right or left; its actions are there for a screen reader and by holding, too. */
@Composable fun SwipeRow(right: SwipeAction?, left: SwipeAction?, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val threshold = with(LocalDensity.current) { THRESHOLD.toPx() }
    val at = remember { Animatable(0f) }
    var width by remember { mutableFloatStateOf(1f) }
    var past by remember { mutableStateOf(false) }
    val r by rememberUpdatedState(right)
    val l by rememberUpdatedState(left)
    val state = rememberDraggableState { by ->
        val next = (at.value + by).coerceIn(if (l == null) 0f else -width, if (r == null) 0f else width)
        scope.launch { at.snapTo(next) }
        val now = abs(next) >= threshold
        if (now != past) { past = now; haptics.performHapticFeedback(if (now) HapticFeedbackType.GestureThresholdActivate else HapticFeedbackType.SegmentTick) }
    }
    val action = if (at.value > 0) right else if (at.value < 0) left else null
    Box(
        modifier.fillMaxWidth().onSizeChanged { width = it.width.toFloat() }
            .drawBehind { action?.let { drawRect(it.color) } }
            .semantics { customActions = listOfNotNull(right, left).map { a -> CustomAccessibilityAction(a.label) { a.act(); true } } }
            .draggable(state, Orientation.Horizontal, onDragStopped = { velocity ->
                val value = at.value
                val a = if (value > 0) r else l
                past = false
                // a quick flick counts too, once the row has moved a little
                val meant = abs(value) >= threshold || (abs(velocity) > 2200 && abs(value) > threshold / 3 && (velocity > 0) == (value > 0))
                if (a == null || !meant) at.animateTo(0f)
                else {
                    if (a.leaves) at.animateTo(if (value > 0) width else -width, tween(160))
                    a.act()
                    if (!a.leaves) at.animateTo(0f)
                    // still here a moment later (the action was not possible): back in its place
                    else { kotlinx.coroutines.delay(700); at.animateTo(0f) }
                }
            }),
    ) {
        if (action != null) Row(
            Modifier.matchParentSize().padding(horizontal = 22.dp).clearAndSetSemantics {}, if (at.value > 0) Arrangement.Start else Arrangement.End, Alignment.CenterVertically,
        ) {
            if (at.value > 0) { Icon(action.icon, null, Modifier.size(22.dp), tint = Color.White); Spacer(Modifier.width(8.dp)) }
            Text(action.label, color = Color.White, style = MaterialTheme.typography.labelLarge)
            if (at.value < 0) { Spacer(Modifier.width(8.dp)); Icon(action.icon, null, Modifier.size(22.dp), tint = Color.White) }
        }
        Box(Modifier.offset { IntOffset(at.value.roundToInt(), 0) }.background(MaterialTheme.colorScheme.background)) { content() }
    }
}

fun Modifier.tapOrHold(holdLabel: String, hold: () -> Unit, tap: () -> Unit) = combinedClickable(onLongClickLabel = holdLabel, onLongClick = hold, onClick = tap)

// ── Sheets ───────────────────────────────────────────────────────────────────

/**
 * `stays`: something is written or chosen in it, so a tap beside it does not close it. Back and a swipe down do, but
 * ask first while there is something `unsaved`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable fun Sheet(title: String, sub: String = "", close: () -> Unit, stays: Boolean = false, unsaved: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    var leaving by remember { mutableStateOf(false) }
    val asks = rememberUpdatedState(unsaved)
    // (a swipe that is refused lets the sheet come up again)
    val mayHide = remember { { to: SheetValue -> (to != SheetValue.Hidden || !asks.value).also { if (!it) leaving = true } } }
    ModalBottomSheet(
        close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true, confirmValueChange = mayHide), containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        properties = ModalBottomSheetProperties(shouldDismissOnBackPress = !unsaved, shouldDismissOnClickOutside = !stays),
    ) {
        BackHandler(unsaved) { leaving = true }
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 20.dp)) {
            SheetTitle(title, sub)
            content()
        }
    }
    if (leaving) AlertDialog(
        { leaving = false }, title = { Text(stringResource(R.string.sheet_leave)) }, text = { Text(stringResource(R.string.sheet_leave_text)) },
        confirmButton = { TextButton({ leaving = false }) { Text(stringResource(R.string.sheet_stay)) } },
        dismissButton = { TextButton({ leaving = false; close() }) { Text(stringResource(R.string.discard), color = MaterialTheme.colorScheme.error) } },
    )
}

@Composable fun SheetTitle(title: String, sub: String = "") = Column(Modifier.padding(horizontal = 22.dp).padding(bottom = 10.dp)) {
    Text(title, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleLarge)
    if (sub.isNotEmpty()) Text(sub, Modifier.padding(top = 4.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable fun SheetOption(icon: ImageVector, title: String, sub: String = "", indent: Int = 0, on: Boolean = false, onClick: () -> Unit) =
    SheetOption({ IconTile(icon, 44.dp) }, title, sub, indent, on, onClick)

/** A wiki page to choose, with its mark. */
@Composable fun PageOption(title: String, sub: String = "", indent: Int = 0, on: Boolean = false, onClick: () -> Unit) {
    val mark = remember(title) { PageMark.of(title) }
    SheetOption({ PageTile(mark, 44.dp) }, mark.title, sub, indent, on, onClick)
}

@Composable private fun SheetOption(tile: @Composable () -> Unit, title: String, sub: String, indent: Int, on: Boolean, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().background(if (on) MaterialTheme.colorScheme.surfaceVariant else Color.Transparent).clickable(onClick = onClick).heightIn(min = 60.dp)
        .padding(start = 22.dp + 18.dp * indent.coerceAtMost(6), end = 22.dp, top = 8.dp, bottom = 8.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
) {
    tile()
    Column(Modifier.weight(1f)) {
        Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (sub.isNotEmpty()) Text(sub, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable fun SheetButton(label: String, enabled: Boolean = true, onClick: () -> Unit) =
    Button(onClick, Modifier.fillMaxWidth().padding(horizontal = 22.dp).padding(top = 16.dp).height(56.dp), enabled = enabled) { Text(label, style = MaterialTheme.typography.titleMedium) }

@Composable fun Group(label: String, content: @Composable () -> Unit) = Column(Modifier.padding(horizontal = 22.dp).padding(top = 12.dp)) {
    Text(label, Modifier.padding(bottom = 6.dp), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    content()
}

// ── Times ────────────────────────────────────────────────────────────────────

/** A day as people say it: today, tomorrow, a weekday this week, else the date. */
@Composable fun dayName(day: LocalDate, today: LocalDate = LocalDate.now()): String = when (day.toEpochDay() - today.toEpochDay()) {
    0L -> stringResource(R.string.today)
    1L -> stringResource(R.string.tomorrow)
    -1L -> stringResource(R.string.yesterday)
    else -> formatDay(day, if (day.year == today.year) "EEEdMMM" else "EEEdMMMy")
}

fun formatDay(day: LocalDate, skeleton: String): String {
    val locale = Locale.getDefault()
    return day.format(DateTimeFormatter.ofPattern(DateFormat.getBestDateTimePattern(locale, skeleton), locale))
}

/** When a mail came, in a list: the time today, the weekday in the last six days, else the date. */
@Composable fun mailTime(epoch: Long?): String {
    if (epoch == null) return ""
    val context = LocalContext.current
    val day = java.time.Instant.ofEpochSecond(epoch).atZone(ZoneId.systemDefault()).toLocalDate()
    val today = LocalDate.now()
    return when {
        day == today -> DateFormat.getTimeFormat(context).format(Date(epoch * 1000))
        day < today && day > today.minusDays(7) -> formatDay(day, "EEE")
        else -> formatDay(day, if (day.year == today.year) "dMMM" else "dMMMy")
    }
}

@Composable fun fullTime(epoch: Long?): String = if (epoch == null) "" else DateUtils.formatDateTime(LocalContext.current, epoch * 1000, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_WEEKDAY or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_ALL)

@Composable fun clock(time: LocalTime): String {
    val context = LocalContext.current
    return time.format(DateTimeFormatter.ofPattern(DateFormat.getBestDateTimePattern(Locale.getDefault(), if (DateFormat.is24HourFormat(context)) "Hmm" else "hmma"), Locale.getDefault()))
}
