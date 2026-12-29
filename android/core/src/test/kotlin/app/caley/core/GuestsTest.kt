package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class GuestsTest {
    private val home = Identity("home", "a", email = "me@home.example")
    private val work = Identity("work", "b", email = "me@work.example", isDefault = true)
    private val both = listOf(home, work)
    private val ben = Attendee("Ben", "ben@acme.example")
    private fun event(organizer: String = "", guests: List<Attendee> = listOf(ben), serverTells: Boolean = false) = Event(account = "", uid = "u", attendees = guests, organizer = organizer, serverTells = serverTells)

    @Test fun `the user is asked about guests, and as whom only before they were invited`() {
        val new = Guests(event(), both)
        assertTrue(new.asks); assertFalse(new.know); assertNull(new.untold)
        assertEquals(both to work, new.choices to new.writeAs(null))
        assertEquals(home, new.writeAs("home"))
        val sent = Guests(event("Me@home.example", listOf(Attendee("", "me@home.example"), ben)), both)
        assertTrue(sent.asks && sent.know && sent.choices.isEmpty())
        assertEquals(home, sent.writeAs("work"))
        // (the last one was taken out: they may be told)
        Guests(event("me@home.example", emptyList()), both).let { assertTrue(it.asks); assertFalse(it.know) }
    }

    @Test fun `nobody is asked where Caley cannot mail, and it is said why`() {
        assertFalse(Guests(event(guests = emptyList()), both).asks)
        for ((guests, why) in listOf(
            Guests(event(serverTells = true), both) to Untold.SERVER,
            Guests(event("ann@acme.example"), both) to Untold.NOT_YOURS,
            Guests(event(), emptyList()) to Untold.NO_IDENTITY,
        )) { assertFalse(guests.asks || guests.know); assertEquals(why, guests.untold) }
        assertNull(Guests(event(guests = emptyList()), emptyList()).untold)
    }
}
