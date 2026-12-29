package app.caley.core

import java.time.LocalDate
import java.time.LocalDateTime
import java.util.Locale
import kotlin.test.Test
import kotlin.test.assertEquals

class TitleTimeTest {
    /** a Wednesday */
    private val today = LocalDate.parse("2027-03-03")
    private val from = EventDraft(start = LocalDateTime.parse("2027-03-10T17:00"))

    private fun EventDraft.said() = "$title | " + (if (allDay) "$firstDay" + (if (lastDay != firstDay) "/$lastDay" else "") else "$start/" + (if (lastDay == firstDay) end.toLocalTime() else end)) + (rule?.let { " ${it.freq}${it.byDay.joinToString("") { d -> " $d" }}" } ?: "")
    private fun check(locale: Locale, vararg cases: Pair<String, List<String>>) = assertEquals(
        cases.joinToString("\n") { (t, said) -> "$t => $said" },
        cases.joinToString("\n") { (t, _) -> "$t => ${TitleTime.read(t, today, locale).map { it.into(from).said() }}" },
    )

    @Test fun english() = check(
        Locale.US,
        "Dentist tomorrow 3pm" to listOf("Dentist | 2027-03-04T15:00/16:00"),
        "Dentist tomorrow at 3" to listOf("Dentist | 2027-03-04T15:00/16:00", "Dentist | 2027-03-04T03:00/04:00"),
        "Lunch with Ann Fri 12:30-14:00" to listOf("Lunch with Ann | 2027-03-05T12:30/14:00"),
        "10 Lunch" to listOf("Lunch | 2027-03-10T10:00/11:00", "Lunch | 2027-03-10T22:00/23:00"),
        "Call 3-5pm" to listOf("Call | 2027-03-10T15:00/17:00"),
        "Call 11-1pm" to listOf("Call | 2027-03-10T11:00/13:00"),
        "Party on Saturday from 8pm to 2am" to listOf("Party | 2027-03-06T20:00/2027-03-07T02:00"),
        "Trip March 12-14" to listOf("Trip | 2027-03-12/2027-03-14"),
        "Rent Jan 1st" to listOf("Rent | 2028-01-01T17:00/18:00"),
        "Review 3/15 9:30 am" to listOf("Review | 2027-03-15T09:30/10:30"),
        "Board next Tuesday noon for 2 hours" to listOf("Board | 2027-03-09T12:00/14:00"),
        "Review in two weeks" to listOf("Review | 2027-03-17T17:00/18:00"),
        "Cinema tonight 8" to listOf("Cinema | 2027-03-03T20:00/21:00"),
        "Yoga every Tuesday 7pm" to listOf("Yoga | 2027-03-09T19:00/20:00 WEEKLY TU"),
        "Standup daily 9:15 am 15 min" to listOf("Standup | 2027-03-10T09:15/09:30 DAILY"),
        "Tea half past 3 pm" to listOf("Tea | 2027-03-10T15:30/16:30"),
        "Fair Friday all day" to listOf("Fair | 2027-03-05"),
        "Conference Mon to Wed" to listOf("Conference | 2027-03-08/2027-03-10"),
        "Walk tomorrow morning" to listOf("Walk | 2027-03-04T09:00/10:00"),
    )

    @Test fun german() = check(
        Locale.GERMANY,
        "Zahnarzt morgen 15 Uhr" to listOf("Zahnarzt | 2027-03-04T15:00/16:00"),
        "Zahnarzt morgen um 15.30 Uhr" to listOf("Zahnarzt | 2027-03-04T15:30/16:30"),
        "Morgen früh laufen" to listOf("laufen | 2027-03-04T09:00/10:00"),
        "Dienstag morgen Frühstück" to listOf("Frühstück | 2027-03-09T09:00/10:00"),
        "Mi 14:30 Besprechung" to listOf("Besprechung | 2027-03-10T14:30/15:30"),
        "Essen Do 19:00" to listOf("Essen | 2027-03-04T19:00/20:00"),
        "Urlaub 12.-14.3." to listOf("Urlaub | 2027-03-12/2027-03-14"),
        "Urlaub vom 29.12. bis 3.1." to listOf("Urlaub | 2027-12-29/2028-01-03"),
        "Prüfung am 12.3. um 8 Uhr" to listOf("Prüfung | 2027-03-12T08:00/09:00", "Prüfung | 2027-03-12T20:00/21:00"),
        "Hochzeit 5. Juni 2027" to listOf("Hochzeit | 2027-06-05T17:00/18:00"),
        "Kaffee Freitag halb 4" to listOf("Kaffee | 2027-03-05T15:30/16:30", "Kaffee | 2027-03-05T03:30/04:30"),
        "Workshop übermorgen von 10 bis 16 Uhr" to listOf("Workshop | 2027-03-05T10:00/16:00"),
        "Chor jeden Dienstag 19:30" to listOf("Chor | 2027-03-09T19:30/20:30 WEEKLY TU"),
        "Kino heute Abend um 8" to listOf("Kino | 2027-03-03T20:00/21:00"),
        "Telefonat 14 Uhr 90 Minuten" to listOf("Telefonat | 2027-03-10T14:00/15:30"),
        "Treffen nächste Woche Donnerstag 9:00" to listOf("Treffen | 2027-03-11T09:00/10:00", "Treffen | 2027-03-11T21:00/22:00"),
        "Putzen in 3 Tagen" to listOf("Putzen | 2027-03-06T17:00/18:00"),
    )

    @Test fun `names and numbers are left alone`() {
        for (t in listOf("", "Lunch", "Meeting with 10 people", "Version 2.1", "5 km run", "Morning run", "Do it", "Review PR 126", "Room 12", "Sun cream", "Windows 11 update", "Apollo 13", "May the fourth"))
            assertEquals(emptyList(), TitleTime.read(t, today, Locale.US), t)
        for (t in listOf("Guten Morgen", "So geht das", "Raum 12", "Di Caprio schauen".drop(3), "10 Personen einladen", "Abendessen", "Mittagessen", "99.99.", "31.2."))
            assertEquals(emptyList(), TitleTime.read(t, today, Locale.GERMANY), t)
    }
}
