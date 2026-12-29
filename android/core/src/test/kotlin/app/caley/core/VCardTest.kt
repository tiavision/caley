package app.caley.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class VCardTest {
    private fun read(vararg lines: String) = VCard.read(lines.joinToString("\r\n").toByteArray())

    @Test fun `a card as other programs write it`() {
        val c = read(
            "BEGIN:VCARD", "VERSION:4.0", "N:Brennan;Alice;;;", "FN:Alice Bren", " nan",
            "item1.EMAIL;TYPE=work:alice@acme.example", "item1.X-ABLabel:Billing", "TEL;TYPE=\"cell,voice\":+49 30 1234", "TEL;VALUE=uri:tel:+1-555",
            "item3.TEL:+49 30 98", "item3.X-ABLabel:_$!<Main>!$" + "_",
            "ORG:Acme\\, Inc.;Research", "ADR;TYPE=home:;;Main St 1\\nFloor 2;Berlin;;10115;Germany", "END:VCARD", "BEGIN:VCARD", "N:Doe;Jane", "TEL:1", "END:VCARD",
        )
        assertEquals(listOf("Alice Brennan", "Jane Doe"), c.map { it.name })
        assertEquals(listOf(Typed("alice@acme.example", "work", "Billing")), c[0].emails)
        assertEquals(listOf(Typed("+49 30 1234", "mobile"), Typed("+1-555", "other"), Typed("+49 30 98", "other")), c[0].phones)
        assertEquals("Acme, Inc., Research", c[0].org)
        assertEquals(PostalAddress("Main St 1\nFloor 2", "Berlin", "", "10115", "Germany", "home"), c[0].addresses.single())
    }

    @Test fun `what a phone exports, vCard 2,1`() {
        val c = read("BEGIN:VCARD", "VERSION:2.1", "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BCller;J=C3=B6rg;;;", "FN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:J=C3=B6rg=20=", "M=C3=BCller", "TEL;CELL:0151", "EMAIL;HOME:j@m.example", "END:VCARD").single()
        assertEquals("Jörg Müller", c.name)
        assertEquals(Typed("0151", "mobile"), c.phones.single())
        assertEquals("home", c.emails.single().type)
        assertEquals("Jörg", VCard.read("BEGIN:VCARD\nFN:Jörg\nEND:VCARD".toByteArray(Charsets.ISO_8859_1)).single().name)
    }

    @Test fun `companies, cards without a name, and what is no card`() {
        assertTrue(read("BEGIN:VCARD", "FN:Acme", "X-ABShowAs:COMPANY", "END:VCARD").single().company)
        assertEquals("a@b.example", read("BEGIN:VCARD", "EMAIL:a@b.example", "END:VCARD").single().name)
        assertTrue(read("BEGIN:VCARD", "VERSION:3.0", "END:VCARD").isEmpty())
        assertTrue(read("hello", "FN:Nobody").isEmpty())
        assertTrue(read("BEGIN:VCARD", "FN;ENCODING=QUOTED-PRINTABLE:=", "END:VCARD").isEmpty())
    }

    @Test fun `files are told by type, name and beginning`() {
        assertEquals(FileKind.EVENTS, FileKind.of("text/calendar; charset=utf-8", "x"))
        assertEquals(FileKind.EVENTS, FileKind.of("application/octet-stream", "Invite.ICS"))
        assertEquals(FileKind.PEOPLE, FileKind.of(null, "contact", "BEGIN:VCARD\n"))
        assertNull(FileKind.of("application/pdf", "a.pdf"))
    }

    @Test fun `a mail another app asks for`() {
        val m = OutgoingMail.mailto("mailto:?subject=Link")!!.with(listOf("Doe, a@b.example", "a@b.example"), listOf("c@d.example"), emptyList(), "Extra", "Hello\nyou")
        assertEquals(listOf("Doe", "a@b.example"), m.to)
        assertEquals("Link" to listOf("c@d.example"), m.subject to m.cc)
        assertEquals("Hello\nyou", Markdown.mail(m.body).text)
        assertEquals("a b", OutgoingMail().with(emptyList(), emptyList(), emptyList(), "a\r\nb", "").subject)
    }
}
