package app.caley.core

import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class EventDraftTest {
    private val berlin = ZoneId.of("Europe/Berlin")
    private val calendar = Calendar("a", "/c/")
    /** a Tuesday, one of a series that began on the 5th of January */
    private val weekly = Event(
        "a", "u", "Standup", dtstart = "2027-03-02T09:00:00+01:00", dtend = "2027-03-02T09:30:00+01:00", startDate = "2027-03-02", endDate = "2027-03-02", tz = "Europe/Berlin", isRecurring = true,
        recurrence = Rule("WEEKLY", byDay = listOf("TU"), until = "2027-06-29 07:00:00"), seriesStart = "2027-01-05T09:00:00+01:00", calendar = "/c/", recurrenceId = "2027-03-02T09:00:00+01:00", seriesTz = "Europe/Berlin",
    )

    private fun draft(e: Event, onlyThis: Boolean = false) = EventDraft.of(e, onlyThis, calendar, berlin)
    private fun EventDraft.sent() = fields(berlin).groupBy({ it.first }, { it.second })
    private operator fun Map<String, List<String>>.invoke(name: String) = get(name)?.single()
    private fun Map<String, List<String>>.rule() = invoke("recurrence")?.let { json.decodeFromString<Rule>(it) }
    private fun Map<String, List<String>>.times() = listOf("date", "start_time", "end_date", "end_time", "tz").map { invoke(it) }

    @Test fun `a time is the phone's, whatever zone an event is kept in`() {
        assertEquals(LocalDateTime.parse("2027-03-02T15:00"), Event("a", "u", dtstart = "2027-03-02T09:00:00-05:00").startIn(berlin))
        assertEquals(LocalDateTime.parse("2027-07-02T10:00"), Event("a", "u", dtstart = "2027-07-02T08:00:00Z").startIn(berlin))
        assertEquals(LocalDateTime.parse("2027-07-02T08:00"), Event("a", "u", dtstart = "2027-07-02T08:00:00").startIn(berlin))
        assertEquals(LocalDateTime.parse("2027-07-02T00:00"), Event("a", "u", dtstart = "2027-07-02").startIn(berlin))
    }

    @Test fun `a series that is only given another title stays as it is`() {
        val sent = draft(weekly).copy(title = "Daily").sent()
        assertEquals("Daily", sent("summary"))
        assertEquals("series", sent("scope"))
        assertEquals(listOf("2027-01-05", "09:00", "2027-01-05", "09:30", "Europe/Berlin"), sent.times())
        assertEquals(weekly.recurrence, sent.rule())
        // one its own rule does not name begins it all the same
        assertEquals("2027-01-04", draft(weekly.copy(seriesStart = "2027-01-04T09:00:00+01:00")).sent()("date"))
    }

    @Test fun `a series moves by as many days as the one that is moved, and its rule with it`() {
        val later = draft(weekly).begin(LocalDateTime.parse("2027-03-03T10:00"))
        assertEquals(listOf("WE"), later.rule!!.byDay)
        val sent = later.sent()
        assertEquals(listOf("2027-01-06", "10:00", "2027-01-06", "10:30", "Europe/Berlin"), sent.times())
        assertEquals(listOf("WE"), sent.rule()!!.byDay)
        // the last one is still in it
        assertEquals("2027-06-29 21:59:59", sent.rule()!!.until)
        // of several days only the one
        val two = weekly.copy(recurrence = Rule("WEEKLY", byDay = listOf("MO", "TU")), seriesStart = "2027-01-04T09:00:00+01:00")
        val moved = draft(two).begin(LocalDateTime.parse("2027-03-04T09:00")).sent()
        assertEquals(listOf("MO", "TH"), moved.rule()!!.byDay)
        assertTrue(LocalDate.parse(moved("date")).dayOfWeek.code in listOf("MO", "TH"))
        // the second Tuesday becomes the second Thursday
        val nth = weekly.copy(recurrence = Rule("MONTHLY", byDay = listOf("2TU")), dtstart = "2027-03-09T09:00:00+01:00", recurrenceId = "2027-03-09T09:00:00+01:00", seriesStart = "2027-01-12T09:00:00+01:00")
        val thursday = draft(nth).begin(LocalDateTime.parse("2027-03-11T09:00")).sent()
        assertEquals("2TH" to "2027-01-14", thursday.rule()!!.byDay.single() to thursday("date"))
        assertEquals(listOf(17), Rule("MONTHLY", byMonthDay = listOf(15)).follow(LocalDate.parse("2027-03-15"), LocalDate.parse("2027-03-17")).byMonthDay)
    }

    @Test fun `only one of a series names which, wherever it was moved`() {
        val moved = weekly.copy(dtstart = "2027-03-03T11:00:00+01:00", dtend = "2027-03-03T11:30:00+01:00")
        val sent = draft(moved, onlyThis = true).copy(place = "Here").sent()
        assertEquals("this_instance", sent("scope"))
        assertEquals("2027-03-02T09:00:00+01:00", sent("original_dtstart"))
        assertEquals("2027-03-03", sent("date"))
        assertNull(sent("recurrence"))
        // the series is where it was, whichever of it is opened
        assertEquals(listOf("2027-01-05", "09:00", "2027-01-05", "09:30", "Europe/Berlin"), draft(moved).sent().times())
    }

    @Test fun `an event stays in its zone`() {
        // Mondays at 19:00 in New York are Tuesdays at 1:00 in Berlin
        val far = weekly.copy(
            dtstart = "2027-03-01T19:00:00-05:00", dtend = "2027-03-01T20:00:00-05:00", tz = "America/New_York", seriesTz = "America/New_York",
            recurrenceId = "2027-03-01T19:00:00-05:00", seriesStart = "2027-01-04T19:00:00-05:00", recurrence = Rule("WEEKLY", byDay = listOf("MO")),
        )
        val d = draft(far)
        assertEquals(LocalDateTime.parse("2027-03-02T01:00") to listOf("TU"), d.start to d.rule!!.byDay)
        assertEquals(far.recurrence, d.sent().rule())
        val sent = d.begin(LocalDateTime.parse("2027-03-03T02:00")).sent()
        assertEquals(listOf("2027-01-05", "20:00", "2027-01-05", "21:00", "America/New_York"), sent.times())
        assertEquals(listOf("TU"), sent.rule()!!.byDay)
        // one the server knows no name for, and one without: the phone's
        for (tz in listOf("", "Custom Berlin")) assertEquals("Europe/Berlin", draft(weekly.copy(tz = tz, seriesTz = tz)).sent()("tz"))
    }

    @Test fun `days and times`() {
        val trip = Event("a", "u", "Trip", dtstart = "2027-03-02", dtend = "2027-03-05", startDate = "2027-03-02", endDate = "2027-03-04", isAllDay = true, calendar = "/c/")
        val d = draft(trip)
        assertEquals(listOf("2027-03-02", null, "2027-03-04", null, "Europe/Berlin"), d.sent().times())
        assertEquals("2027-03-06", d.begin(d.start.plusDays(2)).sent()("end_date"))
        val timed = d.allDay(false).sent()
        assertEquals("false" to "09:00", timed("is_all_day") to timed("start_time"))
        val night = EventDraft("Night", LocalDateTime.parse("2027-03-02T22:00"), LocalDateTime.parse("2027-03-03T02:00"), calendar = calendar)
        assertEquals(night.firstDay, night.allDay(true).lastDay)
        assertEquals(night, night.allDay(true).allDay(false))
        assertEquals(LocalDateTime.parse("2027-03-03T01:00"), night.copy(end = night.start).endAt(LocalTime.of(1, 0)).end)
        assertFalse(night.copy(end = night.start.minusHours(1)).ready)
        // new ones have no name yet
        assertNull(night.sent()("uid")); assertNull(night.sent()("scope"))
    }

    @Test fun `guests and reminders go along`() {
        val e = weekly.copy(
            attendees = listOf(Attendee("Ann", "ann@x.org", "ACCEPTED"), Attendee("", "bob@x.org")),
            alarms = listOf(alarmBefore(60), Alarm("absolute", datetime = "20270302T070000Z"), Alarm("after-end", "5", "1")),
        )
        val sent = draft(e).let { it.copy(guests = it.guests + Attendee("Cy", "cy@x.org")) }.sent()
        assertEquals(listOf("ann@x.org", "bob@x.org", "cy@x.org"), sent["attendee_email"])
        assertEquals(listOf("ACCEPTED", "NEEDS-ACTION", "NEEDS-ACTION"), sent["attendee_partstat"])
        assertEquals(listOf("before-start", "absolute", "after-end"), sent["alarm_direction"])
        assertEquals(listOf("", "2027-03-02T08:00", ""), sent["alarm_datetime"])
        assertEquals(60, alarmBefore(60).minutesBefore)
    }

    @Test fun `the ways to repeat`() {
        val day = LocalDate.parse("2027-03-02")
        for (r in Repeat.entries - Repeat.OWN) assertEquals(r, r.rule(day, null).kind(day))
        assertEquals(Repeat.OWN, Rule("WEEKLY", 3).kind(day))
        assertEquals(Repeat.OWN, Rule("MONTHLY", byDay = listOf("1TU")).kind(day))
        assertEquals("2027-06-29", Repeat.DAILY.rule(day, weekly.recurrence)!!.until?.take(10))
        // chosen on the day shown, the series begins on one the rule has
        val monthly = draft(weekly).let { it.copy(rule = Repeat.MONTHLY.rule(it.firstDay, it.rule)) }.sent()
        assertEquals("2027-01-02", monthly("date"))
        // no longer repeating, it is the one that was shown
        assertEquals("2027-03-02", draft(weekly).copy(rule = null).sent()("date"))
        // an all-day event ends with a day, not a moment
        assertEquals("2027-06-29", draft(weekly).allDay(true).sent().rule()!!.until)
    }
}
