package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class MailLinesTest {
    private fun mail(uid: Long, from: String, subject: String, talk: Long? = null, box: String = "INBOX", read: Boolean = true, flagged: Boolean = false) =
        Mail(uid, "a", box, from = from, subject = subject, sentAt = uid * 100, isRead = read, isFlagged = flagged, conversation = talk, elsewhere = box != "INBOX")

    // as the server sends them: the folder's own mails first
    private val list = listOf(
        mail(9, "Cem <c@x.example>", "Lunch"),
        mail(8, "Ann <a@x.example>", "Re: Plan", 1, read = false), mail(3, "Bob <b@x.example>", "AW: Plan", 1, read = false, flagged = true), mail(2, "Ann <a@x.example>", "Plan", 1),
        mail(5, "Me <me@x.example>", "Re: Plan", 1, box = "Sent"),
    )

    @Test fun `a conversation is one line, and what is done to it is about this folder's mails`() {
        val (lunch, talk) = list.asLines()
        assertEquals(MailLine.Kind.MAIL, lunch.kind)
        assertEquals(listOf("Ann", null, "Bob"), talk.who)
        assertEquals("Plan", talk.subject)
        assertEquals(listOf(2L, 3L, 5L, 8L), talk.all.map { it.uid })
        assertEquals(listOf(8L, 3L, 2L), talk.mails.map { it.uid })
        assertEquals(3L, talk.mail.uid, "the first unread one is opened")
        assertEquals(800L, talk.sentAt)
        assertFalse(talk.isRead)
        assertTrue(talk.isFlagged)
        assertEquals(2, MailList(list, 2).shown)
    }

    @Test fun `unfolded, its mails are below it, the oldest first`() {
        val unfolded = list.asLines()[1].unfolding(emptySet())
        val lines = list.asLines(unfolded)
        assertEquals(listOf(9L, 3L, 2L, 3L, 5L, 8L), lines.map { it.mail.uid })
        assertEquals(lines.size, lines.distinctBy { it.key }.size)
        assertEquals(listOf("", "", "", ""), lines.drop(2).map { it.subject })
        assertEquals(listOf(9L, 2L, 3L, 5L, 8L), lines.toRead().map { it.uid })
        assertEquals(listOf(9L, 3L), list.asLines().toRead().map { it.uid })
        // a new mail of it leaves it unfolded
        assertTrue((listOf(mail(10, "Bob <b@x.example>", "Re: Plan", 1)) + list).asLines(unfolded).first().open)
        assertEquals(emptySet(), lines[1].folding(unfolded))
    }

    @Test fun `without its mails of this folder a conversation is gone, and a single one left stands by itself`() {
        assertEquals(listOf(9L), list.filter { it.elsewhere || it.conversation == null }.asLines().map { it.mail.uid })
        val one = list.filter { it.uid == 9L || it.uid == 3L }.asLines()
        assertEquals(listOf(MailLine.Kind.MAIL, MailLine.Kind.MAIL), one.map { it.kind })
        assertEquals("AW: Plan", one[1].subject)
    }
}
