package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class InvitationTest {
    private val me = Invitation.Person("Me", "me@home.example")
    private val ann = Invitation.Person("Ann", "ann@acme.example")
    private val event = Event(
        account = "", uid = "u", attendees = listOf(Attendee("Ann", "ANN@acme.example"), Attendee("", "Me@home.example"), Attendee("Ben", "ben@acme.example"), Attendee("", "carla@acme.example")),
    )
    private val asked = Invitation("request", event, organizer = ann, invited = me)

    @Test fun `only what the calendar does not know better is answered`() {
        assertTrue(asked.canAnswer && asked.asksCalendar)
        assertTrue(asked.copy(standing = "newer").canAnswer)
        assertFalse(asked.copy(standing = "newer").asksCalendar)
        for (none in listOf(asked.copy(standing = "older"), asked.copy(standing = "foreign"), asked.copy(invited = null), asked.copy(kind = "cancel"))) assertFalse(none.canAnswer)
        assertFalse(asked.canRemove)
        assertEquals(listOf(false, true, true, false, false), listOf("new", "newer", "same", "older", "foreign").map { asked.copy(kind = "cancel", standing = it).canRemove })
    }

    @Test fun `what was taken out of the calendar can be accepted again`() {
        assertEquals(listOf(true, true, false, false), listOf("ACCEPTED", "TENTATIVE", "DECLINED", null).map { asked.copy(answer = it).wasRemoved })
        assertFalse(asked.copy(answer = "ACCEPTED", standing = "same").wasRemoved)
    }

    @Test fun `the guests are the others`() = assertEquals(listOf("Ben", "carla@acme.example"), asked.guests)

    @Test fun `the server's code is read out of its answer`() {
        assertEquals("not_told", Invitation.problem(HttpError(502, """{"error":"not_told","detail":"no"}""")))
        assertEquals("", Invitation.problem(HttpError(502, "<html>")))
    }
}
