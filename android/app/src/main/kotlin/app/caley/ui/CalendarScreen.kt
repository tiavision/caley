package app.caley.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.caley.R
import app.caley.Topic
import app.caley.core.Event
import app.caley.core.MonthGrid
import app.caley.core.Task
import app.caley.core.WeekItem
import app.caley.core.end
import app.caley.core.fitWeek
import app.caley.core.start
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.YearMonth
import java.time.temporal.ChronoUnit
import java.time.temporal.TemporalAdjusters
import kotlin.math.ceil
import kotlinx.coroutines.launch

private val EPOCH_MONTH = YearMonth.of(1970, 1)
private const val DAYS = 60_000
private val LocalDate.monday get() = with(TemporalAdjusters.previousOrSame(DayOfWeek.MONDAY))

/** The days shown with what lies on them, a month at a time as the phone keeps them. */
class Days(private val events: Map<String, List<Event>>, private val tasks: Map<String, List<Task>>, private val hidden: Set<String>) {
    fun events(day: LocalDate) = events["$day"].orEmpty().filter { it.key !in hidden }.sortedWith(compareBy({ !it.isAllDay }, { it.dtstart }))
    fun tasks(day: LocalDate) = tasks["$day"].orEmpty().filter { it.key !in hidden }
}

@Composable fun days(months: List<YearMonth>): Days {
    val repo = LocalCaley.current.repo
    val queries = months.distinct().map { MonthGrid(it) }.map { repo.events(it.first, it.last) }
    val loaded = load(queries, Topic.EVENTS)
    val tasks = load(repo.tasks(), Topic.TASKS).value.orEmpty()
    val gone = hidden()
    val all = loaded.all
    return remember(all, tasks, gone) { Days(all.flatten().associate { it.date to it.events }, tasks.filter { it.day != null && it.status != "cancelled" && !it.isDone }.groupBy { it.day!! }, gone) }
}

@Composable fun CalendarScreen() {
    val nav = LocalNav.current
    var day by rememberSaveable { mutableStateOf(LocalDate.now().toEpochDay()) }
    val settings = LocalCaley.current.settings
    var month by rememberSaveable { mutableStateOf(settings.month) }
    // a day tapped in the month: Back leads there, and the month stays what is remembered
    var inMonth by rememberSaveable { mutableStateOf(false) }
    val choose = { m: Boolean -> month = m; inMonth = false; settings.month = m }
    BackHandler(inMonth && !month) { month = true; inMonth = false }
    val shown = LocalDate.ofEpochDay(day)
    LaunchedEffect(nav.day) { nav.day?.let { day = it.toEpochDay(); month = false; inMonth = false; nav.day = null } }
    val today = LocalDate.now()
    var picking by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxSize()) {
        Column {
            // (large type on a small phone: the short name, whole)
            val narrow = LocalConfiguration.current.screenWidthDp / LocalDensity.current.fontScale < 330
            TopBar(formatDay(shown, if (shown.year != today.year) "MMMy" else if (narrow) "MMM" else "MMMM"), titleTap = { picking = true }) {
                if (shown != today) Act(Icons.Today, stringResource(R.string.today)) { day = today.toEpochDay() }
                Segments(month, choose)
                Act(Icons.Search, stringResource(R.string.search)) { nav.controller.navigate(SearchRoute) }
            }
            if (month) MonthView(shown, { day = it.toEpochDay() }, Modifier.weight(1f)) { day = it.toEpochDay(); month = false; inMonth = true }
            else DayView(shown, { day = it.toEpochDay() }, Modifier.weight(1f)) { choose(true) }
        }
        // (the month uses the whole height: there a tap on a day leads to its events and to this button)
        if (!month) Fab(Icons.Plus, stringResource(R.string.event), stringResource(R.string.new_event), Modifier.align(Alignment.BottomEnd)) { nav.over = Over.NewEvent(day = shown) }
    }
    if (picking) PickDay(shown, { picking = false }) { day = it.toEpochDay(); picking = false }
}

@Composable private fun Segments(month: Boolean, pick: (Boolean) -> Unit) = Row(Modifier.padding(end = 2.dp)) {
    for (m in listOf(false, true)) Box(Modifier.height(48.dp).clip(CircleShape).clickable(role = Role.Tab) { pick(m) }.semantics { selected = m == month }, Alignment.Center) {
        Text(
            stringResource(if (m) R.string.month else R.string.day), Modifier.background(if (m == month) MaterialTheme.colorScheme.primaryContainer else Color.Transparent, CircleShape).padding(horizontal = 12.dp, vertical = 6.dp),
            style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold, color = if (m == month) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

// ── A day, its week above ────────────────────────────────────────────────────

@Composable private fun DayView(day: LocalDate, pick: (LocalDate) -> Unit, modifier: Modifier, toMonth: () -> Unit) {
    val days = days(listOf(YearMonth.from(day.monday), YearMonth.from(day), YearMonth.from(day.plusDays(7)), YearMonth.from(day.minusDays(7))))
    Column(modifier) {
        WeekStrip(day, days, pick, toMonth)
        val pager = rememberPagerState(day.toEpochDay().toInt()) { DAYS }
        LaunchedEffect(day) { if (pager.settledPage != day.toEpochDay().toInt()) pager.scrollToPage(day.toEpochDay().toInt()) }
        LaunchedEffect(pager.settledPage) { if (pager.settledPage != day.toEpochDay().toInt()) pick(LocalDate.ofEpochDay(pager.settledPage.toLong())) }
        HorizontalPager(pager, Modifier.weight(1f).fillMaxWidth(), key = { it }, verticalAlignment = Alignment.Top) { DayList(LocalDate.ofEpochDay(it.toLong()), days) }
    }
}

@Composable private fun WeekStrip(day: LocalDate, days: Days, pick: (LocalDate) -> Unit, toMonth: () -> Unit) {
    val scope = rememberCoroutineScope()
    val week = ChronoUnit.WEEKS.between(LocalDate.EPOCH.monday, day.monday).toInt()
    val pager = rememberPagerState(week) { DAYS / 7 }
    LaunchedEffect(week) { if (pager.settledPage != week) pager.animateScrollToPage(week) }
    // another week: the same weekday of it
    LaunchedEffect(pager.settledPage) { if (pager.settledPage != week && !pager.isScrollInProgress) pick(day.plusWeeks(pager.settledPage - week.toLong())) }
    var pulled by remember { mutableFloatStateOf(0f) }
    val far = with(LocalDensity.current) { 40.dp.toPx() }
    Column(Modifier.draggable(rememberDraggableState { pulled += it }, Orientation.Vertical, onDragStarted = { pulled = 0f }, onDragStopped = { if (pulled > far) toMonth() })) {
        HorizontalPager(pager, Modifier.fillMaxWidth().padding(horizontal = 12.dp), key = { it }) { page ->
            Row {
                for (i in 0L..6L) {
                    val d = LocalDate.EPOCH.monday.plusWeeks(page.toLong()).plusDays(i)
                    val on = d == day
                    val busy = days.events(d)
                    val label = formatDay(d, "EEEEdMMMM") + if (busy.isEmpty()) "" else ", " + pluralStringResource(R.plurals.events, busy.size, busy.size)
                    Column(
                        Modifier.weight(1f).clip(RoundedCornerShape(18.dp)).clickable { pick(d) }.clearAndSetSemantics { contentDescription = label; selected = on; onClick { pick(d); true } }.padding(vertical = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(formatDay(d, "EEEEE").take(2), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Box(Modifier.padding(top = 2.dp).size(38.dp).background(if (on) MaterialTheme.colorScheme.primary else Color.Transparent, CircleShape), Alignment.Center) {
                            Text("${d.dayOfMonth}", fontWeight = if (on || d == LocalDate.now()) FontWeight.Bold else FontWeight.Normal, color = if (on) MaterialTheme.colorScheme.onPrimary else if (d == LocalDate.now()) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface)
                        }
                        Row(Modifier.height(8.dp).padding(top = 3.dp), Arrangement.spacedBy(3.dp)) { for (c in busy.map { it.color }.distinct().take(3)) Box(Modifier.size(5.dp).background(calendarColor(c), CircleShape)) }
                    }
                }
            }
        }
        Box(Modifier.fillMaxWidth().height(24.dp).clickable(onClickLabel = stringResource(R.string.show_month), onClick = toMonth), Alignment.Center) { Box(Modifier.size(32.dp, 4.dp).background(MaterialTheme.colorScheme.outlineVariant, CircleShape)) }
    }
}

@Composable private fun DayList(day: LocalDate, days: Days) {
    val nav = LocalNav.current
    val events = days.events(day)
    val tasks = days.tasks(day)
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 96.dp)) {
        Head(dayName(day), if (day == LocalDate.now()) "" else formatDay(day, "EEEE"))
        if (events.isEmpty() && tasks.isEmpty()) Empty(stringResource(R.string.nothing_planned))
        for (e in events) EventRow(e, day) { nav.over = Over.OneEvent(e) }
        if (tasks.isNotEmpty()) { Head(stringResource(R.string.tasks)); for (t in tasks) TaskRow(t) }
    }
}

@Composable fun EventRow(e: Event, day: LocalDate, tap: () -> Unit) {
    val color = calendarColor(e.color)
    val past = e.end < LocalDateTime.now()
    val from = e.start.toLocalDate()
    val to = e.end.toLocalDate()
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 3.dp).clip(RoundedCornerShape(18.dp)).background(color.asGround().copy(alpha = if (past) .55f else 1f)).clickable(onClick = tap)
            .drawBehind { drawRect(color, size = Size(4.dp.toPx(), size.height)) }.heightIn(min = 60.dp).padding(start = 18.dp, end = 14.dp, top = 10.dp, bottom = 10.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.width(64.dp)) {
            if (e.isAllDay || (from < day && to > day)) Text(stringResource(R.string.all_day), style = MaterialTheme.typography.bodySmall)
            else {
                Text(if (from < day) "…" else clock(e.start.toLocalTime()), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
                Text(if (to > day) "…" else clock(e.end.toLocalTime()), style = MaterialTheme.typography.bodySmall)
            }
        }
        Column(Modifier.weight(1f)) {
            Text(e.summary.ifBlank { stringResource(R.string.untitled) }, style = MaterialTheme.typography.titleMedium)
            if (e.location.isNotBlank()) Text(e.location, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (e.isRecurring) Icon(Icons.Repeat, stringResource(R.string.repeats), Modifier.size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

// ── The whole month at one glance ────────────────────────────────────────────

@Composable private fun MonthView(day: LocalDate, pick: (LocalDate) -> Unit, modifier: Modifier, open: (LocalDate) -> Unit) {
    val now = ChronoUnit.MONTHS.between(EPOCH_MONTH, YearMonth.from(day)).toInt()
    val pager = rememberPagerState(now) { 12 * 160 }
    LaunchedEffect(now) { if (pager.settledPage != now) pager.scrollToPage(now) }
    LaunchedEffect(pager.settledPage) { if (pager.settledPage != now) pick(EPOCH_MONTH.plusMonths(pager.settledPage.toLong()).let { m -> if (m == YearMonth.now()) LocalDate.now() else m.atDay(1) }) }
    val month = YearMonth.from(day)
    val days = days(listOf(month, month.minusMonths(1), month.plusMonths(1)))
    Column(modifier) {
        Row(Modifier.fillMaxWidth().height(22.dp)) {
            for (i in 0L..6L) Text(formatDay(day.monday.plusDays(i), "EEE"), Modifier.weight(1f).padding(end = 4.dp), textAlign = TextAlign.End, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        HorizontalPager(pager, Modifier.weight(1f), key = { it }) { Month(EPOCH_MONTH.plusMonths(it.toLong()), days, open) }
    }
}

/** An event or a task as a month shows it. */
private class Chip(val title: String, val color: String, val task: Boolean, val key: String, val began: Boolean = false, val goesOn: Boolean = false)

@Composable private fun Month(month: YearMonth, days: Days, open: (LocalDate) -> Unit) = BoxWithConstraints(Modifier.fillMaxSize()) {
    val weeks = MonthGrid(month).weeks
    val density = LocalDensity.current
    // (larger type as the user has it, up to where a title would be a few letters)
    val scale = density.fontScale.coerceAtMost(1.6f)
    val head = 18.dp * scale.coerceAtMost(1.3f)
    // (whole pixels, as text is laid out: else the last line would not fit)
    val line = with(density) { ceil((12.dp * scale).toPx()).toDp() }
    val style = with(density) {
        MaterialTheme.typography.bodySmall.copy(
            fontSize = (10.dp * scale).toSp(), lineHeight = line.toSp(), letterSpacing = 0.sp, fontWeight = FontWeight.Medium, hyphens = Hyphens.Auto, lineBreak = LineBreak.Paragraph,
            lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None), platformStyle = PlatformTextStyle(includeFontPadding = false),
        )
    }
    val width = maxWidth / 7
    val room = maxHeight / weeks.size - head - 1.dp
    val measurer = rememberTextMeasurer(0)
    Column {
        for (week in weeks) {
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
            val fit = remember(week, days, room, width, style) {
                val textWidth = with(density) { (width - CHIP_START - CHIP_END - CHIP_GAP * 2).roundToPx().coerceAtLeast(1) }
                fitWeek(weekItems(week, days), room.value, line.value, CHIP_PAD.value) { measurer.measure(it.title, style, constraints = Constraints(maxWidth = textWidth)).lineCount }
            }
            Box(Modifier.weight(1f).clipToBounds()) {
                Row { for ((i, d) in week.withIndex()) Cell(d, YearMonth.from(d) == month, days, fit.more[i], head, style, Modifier.weight(1f)) { open(d) } }
                // (what a day shows is said by its cell, and a tap goes to it)
                for (c in fit.chips) key(c.what.key, c.first) {
                    val inside = (c.first..c.last).any { YearMonth.from(week[it]) == month }
                    Box(
                        Modifier.offset(width * c.first + CHIP_GAP, head + c.top.dp).size(width * (c.last - c.first + 1) - CHIP_GAP * 2, line * c.lines + CHIP_PAD - 1.dp)
                            .clearAndSetSemantics { }.alpha(if (inside) 1f else .55f),
                    ) { ChipView(c.what, c.lines, style) }
                }
            }
        }
    }
}

private val CHIP_GAP = 1.5.dp
private val CHIP_START = 4.dp
private val CHIP_END = 1.dp
/** above and below the text, and the gap to the next */
private val CHIP_PAD = 3.dp

/** What lies on a week, in the order it is shown: an event of several days once. */
private fun weekItems(week: List<LocalDate>, days: Days): List<WeekItem<Chip>> {
    val (monday, sunday) = week.first() to week.last()
    fun date(text: String, or: LocalDate) = runCatching { LocalDate.parse(text) }.getOrDefault(or)
    val seen = mutableSetOf<String>()
    return week.flatMapIndexed { i, day ->
        days.events(day).mapNotNull { e ->
            val key = "${e.key}|${e.startDate}"
            if (!seen.add(key)) return@mapNotNull null
            val end = date(e.endDate, day)
            val last = end.coerceIn(day, maxOf(day, sunday))
            WeekItem(Chip(e.summary, e.color, false, key, began = date(e.startDate, day) < day, goesOn = end > sunday), i, ChronoUnit.DAYS.between(monday, last).toInt())
        } + days.tasks(day).map { WeekItem(Chip(it.summary, it.color, true, it.key), i) }
    }
}

@Composable private fun ChipView(chip: Chip, lines: Int, style: TextStyle) {
    val color = calendarColor(chip.color)
    // one line is cut at the edge, where it shows a letter or two more than with an ellipsis
    val text = @Composable { modifier: Modifier -> Text(chip.title, modifier, style = style, maxLines = lines, softWrap = lines > 1, overflow = if (lines > 1) TextOverflow.Ellipsis else TextOverflow.Clip) }
    if (chip.task) Box(Modifier.fillMaxSize().padding(top = 1.dp, end = CHIP_END)) {
        Box(Modifier.padding(top = 2.5.dp).size(7.dp).border(BorderStroke(1.5.dp, color), CircleShape))
        text(Modifier.padding(start = 9.dp))
    } else Box(
        // as on the web: what began in an earlier week has a dashed bar, what goes on in the next is square at its end
        Modifier.fillMaxSize().clip(if (chip.goesOn) RectangleShape else RoundedCornerShape(topEnd = 3.dp, bottomEnd = 3.dp)).background(color.asGround()).drawBehind {
            val bar = 2.dp.toPx()
            if (chip.began) drawLine(color, Offset(bar / 2, 0f), Offset(bar / 2, size.height), bar, pathEffect = PathEffect.dashPathEffect(floatArrayOf(size.height / 5, size.height / 5)))
            else drawRect(color, size = Size(bar, size.height))
        }.padding(start = CHIP_START, top = 1.dp, end = CHIP_END),
    ) { text(Modifier) }
}

@Composable private fun Cell(day: LocalDate, inside: Boolean, days: Days, more: Int, head: Dp, style: TextStyle, modifier: Modifier, open: () -> Unit) {
    val events = days.events(day)
    val rule = MaterialTheme.colorScheme.outlineVariant
    val weekend = day.dayOfWeek >= DayOfWeek.SATURDAY
    val isToday = day == LocalDate.now()
    val label = formatDay(day, "EEEEdMMMM") + if (events.isEmpty()) "" else ", " + pluralStringResource(R.plurals.events, events.size, events.size)
    Row(
        modifier.fillMaxHeight().background(if (weekend) MaterialTheme.colorScheme.surfaceVariant.copy(alpha = .45f) else Color.Transparent).clickable(onClick = open)
            .drawBehind { drawRect(rule, size = Size(1f, size.height)) }.clearAndSetSemantics { contentDescription = label; onClick { open(); true } }.padding(start = 4.dp, end = 2.dp),
        verticalAlignment = Alignment.Top,
    ) {
        // what had no room, beside the number: a line of its own would cost one more
        Box(Modifier.weight(1f).height(head), Alignment.CenterStart) { if (more > 0) Text("+$more", style = style, maxLines = 1, softWrap = false, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        Box(Modifier.height(head), Alignment.Center) {
            Text(
                "${day.dayOfMonth}", (if (isToday) Modifier.background(MaterialTheme.colorScheme.primary, CircleShape) else Modifier).padding(horizontal = 4.dp), fontSize = style.fontSize * 1.15f, lineHeight = style.fontSize * 1.6f, maxLines = 1,
                fontWeight = if (isToday) FontWeight.Bold else FontWeight.Medium,
                color = if (isToday) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface.copy(alpha = if (inside) 1f else .45f),
            )
        }
    }
}
