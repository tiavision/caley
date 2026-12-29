package app.caley.core

import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.util.Locale
import kotlin.test.Test
import kotlin.test.assertEquals

class TitledDraftTest {
    /** a Wednesday */
    private val today = LocalDate.parse("2027-03-03")
    private val new = TitledDraft.of(EventDraft(start = LocalDateTime.parse("2027-03-10T17:00")), today, Locale.US)

    /** typed letter by letter, as a keyboard does */
    private fun TitledDraft.type(text: String) = text.fold(this) { t, c -> t.set(t.draft.copy(title = t.draft.title + c)) }
    private fun TitledDraft.touch(words: String) = plain(marks.first { draft.title.substring(it) == words })
    private val TitledDraft.marked get() = marks.map { draft.title.substring(it) }
    private fun TitledDraft.said() = "${done.title} | " + if (done.allDay) "${done.firstDay}/${done.lastDay}" else "${done.start}/${if (done.lastDay == done.firstDay) done.end.toLocalTime() else done.end}"

    @Test fun `the time in the title is the event's`() {
        val t = new.type("Lunch tomorrow 12:30-14:00 with Ann")
        assertEquals(listOf("tomorrow", "12:30-14:00"), t.marked)
        assertEquals("Lunch with Ann | 2027-03-04T12:30/14:00", t.said())
        assertEquals("Lunch tomorrow 12:30-14:00 with Ann", t.draft.title)
        assertEquals("tomorrow | 2027-03-04T17:00/18:00", new.type("tomorrow").said())
    }

    @Test fun `words touched are words again`() {
        val t = new.type("Lunch tomorrow 12:30-14:00")
        val day = t.touch("tomorrow")
        assertEquals(listOf("12:30-14:00"), day.marked)
        assertEquals("Lunch tomorrow | 2027-03-10T12:30/14:00", day.said())
        assertEquals("Lunch tomorrow 12:30-14:00 | 2027-03-10T17:00/18:00", day.touch("12:30-14:00").said())
        assertEquals("Lunch 12:30-14:00 | 2027-03-04T17:00/18:00", t.touch("12:30-14:00").said())
        // they stay so, wherever they get to
        val on = day.type(" with Ann").let { it.set(it.draft.copy(title = "Big " + it.draft.title)) }
        assertEquals("Big Lunch tomorrow with Ann | 2027-03-10T12:30/14:00", on.said())
        // until they are written anew
        assertEquals("Lunch | 2027-03-05T17:00/18:00", new.type("Lunch Thu").touch("Thu").let { it.set(it.draft.copy(title = "Lunch Fri")) }.said())
    }

    @Test fun `another day may be meant once the first is not`() =
        assertEquals("May 5 party | 2027-03-04T17:00/18:00", new.type("May 5 party tomorrow").touch("May 5").said())

    @Test fun `what is set by hand stays`() {
        val t = new.type("Lunch tomorrow 12:30")
        val later = t.set(t.draft.begin(t.draft.firstDay.atTime(LocalTime.of(13, 0))))
        assertEquals("Lunch with Ann | 2027-03-04T13:00/14:00", later.type(" with Ann").said())
        assertEquals("Lunch tomorrow | 2027-03-10T13:00/14:00", later.touch("tomorrow").said())
        assertEquals("Lunch 12:30 | 2027-03-04T13:00/14:00", later.touch("12:30").said())
        // what is said newly counts again
        assertEquals("Lunch | 2027-03-04T15:00/16:00", later.set(later.draft.copy(title = "Lunch tomorrow 15:00")).said())
        val other = t.set(t.draft.begin(LocalDate.parse("2027-03-20").atTime(12, 30)))
        assertEquals("Lunch 12:30 | 2027-03-20T17:00/18:00", other.touch("12:30").said())
        assertEquals("Trip | 2027-03-13/2027-03-15", new.type("Trip March 12-14").let { it.set(it.draft.begin(it.draft.start.plusDays(1))) }.type(" ").said())
        assertEquals("Party | 2027-03-07T20:00/2027-03-08T02:00", new.type("Party 8pm to 2am").let { it.set(it.draft.begin(LocalDate.parse("2027-03-07").atTime(20, 0))) }.type(" ").said())
        // the rest of the form too
        assertEquals("Harbour", t.set(t.draft.copy(place = "Harbour")).type("!").draft.place)
    }

    @Test fun `either half of the day`() {
        val t = new.type("Call at 8")
        assertEquals("Call | 2027-03-10T08:00/09:00", t.said())
        val evening = t.others.single()
        assertEquals("Call | 2027-03-10T20:00/21:00", evening.said())
        assertEquals("Call Ann | 2027-03-10T20:00/21:00", evening.set(evening.draft.copy(title = "Call Ann at 8")).said())
        assertEquals("Call | 2027-03-10T08:00/09:00", evening.others.single().said())
        assertEquals("Call at 8 | 2027-03-10T17:00/18:00", evening.touch("at 8").said())
    }

    @Test fun `repeats go with their words`() {
        val t = new.type("Yoga every Tuesday 7pm")
        assertEquals("WEEKLY", t.done.rule?.freq)
        assertEquals(null, t.touch("every Tuesday").done.rule)
    }

    @Test fun `an event is not moved by the title it has`() {
        val e = Event(uid = "u", summary = "Party May 5 at 8", dtstart = "2027-03-10T17:00:00", account = "a")
        val t = TitledDraft.of(EventDraft(e.summary, LocalDateTime.parse("2027-03-10T17:00"), event = e), today, Locale.US)
        assertEquals("Party May 5 at 8 | 2027-03-10T17:00/18:00", t.said())
        assertEquals("Party! May 5 at 8 | 2027-03-10T17:00/18:00", t.set(t.draft.copy(title = "Party! May 5 at 8")).said())
        assertEquals("Party May 5 at 8 | 2027-03-04T17:00/18:00", t.type(" tomorrow").said())
        assertEquals("Party at 8 | 2027-05-06T17:00/18:00", t.set(t.draft.copy(title = "Party May 6 at 8")).said())
    }
}
