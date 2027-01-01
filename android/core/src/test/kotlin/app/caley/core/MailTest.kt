package app.caley.core

import java.time.Instant
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class MailTest {
    private val me = Identity("i1", "a", "Jörg Müller", "me@work.example", true)
    private val mail = Mail(
        7, "a", "INBOX", messageId = "<q1@acme.example>", from = "\"Alice Brennan\" <alice@acme.example>", fromAddress = "alice@acme.example",
        to = listOf("me@work.example", "Bob <bob@acme.example>"), cc = listOf("Carol <carol@acme.example>", "bob@acme.example"), subject = "Plans",
    )

    private fun eml(s: String) = MailContent.read(s.trimIndent().replace("\n", "\r\n").toByteArray())

    @Test fun `reads the HTML of an alternative, and text in any charset`() {
        val both = eml("""
            Content-Type: multipart/alternative; boundary=x

            --x
            Content-Type: text/plain

            plain
            --x
            Content-Type: text/html; charset=utf-8
            Content-Transfer-Encoding: quoted-printable

            <p>Gr=C3=BC=C3=9Fe</p><p>zwei</p>
            --x--
        """)
        assertEquals("Grüße\n\nzwei", both.text)
        assertEquals("Grüße", eml("Content-Type: text/plain; charset=iso-8859-1\nContent-Transfer-Encoding: quoted-printable\n\nGr=FC=DFe").text)
        assertEquals("Grüße", eml("Content-Type: text/plain\nContent-Transfer-Encoding: 8bit\n\nGrüße").text)
        assertEquals("hello", eml("Subject: no type\n\nhello").text)
    }

    @Test fun `an attached text is no part of the mail, a forwarded mail is`() {
        val c = eml("""
            Content-Type: multipart/mixed; boundary=x

            --x
            Content-Type: text/plain

            see below
            --x
            Content-Type: text/plain; name=log.txt
            Content-Disposition: attachment; filename=log.txt

            LOG
            --x
            Content-Type: message/rfc822

            Subject: inner

            inner text
            --x--
        """)
        assertEquals("see below\n\ninner text", c.text)
        assertFalse(c.encrypted)
        assertTrue(eml("Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=x\n\n--x\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--x--").encrypted)
        assertTrue(eml("Content-Type: text/plain\n\n-----BEGIN PGP MESSAGE-----\n\nabc\n-----END PGP MESSAGE-----").encrypted)
    }

    @Test fun `nothing of a mail quoted in an answer runs or loads by itself`() {
        val page = Html.quotable(
            """<html><head><meta http-equiv=refresh content="0;url=https://evil.example"><style>p{color:red}</style></head><body onload=x()>
            <script>x()</script><iframe src=https://evil.example></iframe><a href="java&#10;script:x()" onclick=x()>a</a><a href="https://ok.example">b</a>
            <img src="file:///data/x"><img src="cid:logo"><img src="https://t.example/p.gif" srcset="https://u.example/q 2x"><form action=https://evil.example><b>kept</b><input></form></body></html>""",
        )
        for (bad in listOf("p{color:red}", "<script", "x()", "refresh", "iframe", "file:", "srcset", "<form", "<input", "java", "evil")) assertFalse(bad in page, bad)
        for (good in listOf("https://ok.example", "cid:logo", "kept")) assertContains(page, good)
    }

    @Test fun `what the vault is needed for is told by the mail's shape`() {
        fun kind(source: String) = eml(source).let { it.pgp to it.closed }
        assertEquals(MailContent.Pgp.NONE to false, kind("Content-Type: text/plain\n\nHi"))
        assertEquals(MailContent.Pgp.ENCRYPTED to true, kind("Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=x\n\n--x\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--x--"))
        assertEquals(MailContent.Pgp.FOREIGN to true, kind("Content-Type: application/pkcs7-mime; smime-type=enveloped-data\n\nabc"))
        assertEquals(MailContent.Pgp.SIGNED to false, kind("Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=x\n\n--x\nContent-Type: text/plain\n\nHi\n--x\nContent-Type: application/pgp-signature\n\nabc\n--x--"))
        assertEquals(MailContent.Pgp.ENCRYPTED to true, kind("Content-Type: text/plain\n\n-----BEGIN PGP MESSAGE-----\n\nabc\n-----END PGP MESSAGE-----"))
        assertEquals(MailContent.Pgp.INLINE to true, kind("Content-Type: text/plain\n\n-----BEGIN PGP SIGNED MESSAGE-----\n\nabc\n-----BEGIN PGP SIGNATURE-----"))
    }

    @Test fun `a signature is told from the files of a mail`() {
        fun signature(name: String, type: String = "application/octet-stream") = Attachment(name, type).isSignature
        assertTrue(signature("OpenPGP_signature.asc", "application/pgp-signature; name=\"OpenPGP_signature.asc\""))
        assertTrue(signature("attachment", "Application/PGP-Signature"))
        assertTrue(signature("Signature.asc"))
        assertFalse(signature("signature.png", "image/png"))
        assertFalse(signature("my signature.asc.pdf", "application/pdf"))
        assertFalse(signature("OpenPGP_0x1234.asc", "application/pgp-keys"))
    }

    @Test fun `the images a mail loads are known, not its fonts and counting pixels`() {
        val images = Html.images(
            """<style>@import url(https://css.example/x.css); @font-face { src: url(https://font.example/x.woff) } .a { background: url('https://s.example/a.png') }</style>
            <img src='https://t.example:443/a'><img src="https://count.example/p" width=1 height="1px"><img src="CID:logo"><td background="https://td.example/x"></td><div style="background:url(http://b.example:8080/x)">""",
        )
        assertEquals(setOf("https://t.example", "https://s.example", "http://b.example:8080"), images.origins - "https://td.example")
        assertEquals(setOf("logo"), images.contentIds)
    }

    @Test fun `a drawing says how large it is and what is in it`() {
        val d = Drawing("<svg viewBox=\"0 0 57 367\" width=\"57\" height=\"367\"><svg width=\"1\"><text x=\"3\">a &amp; <tspan>b</tspan></text><text>c</text></svg></svg>")
        assertEquals(57f to 367f, d.size)
        assertEquals("a & b, c", d.words)
        assertEquals(null, Drawing(mistake = "no").size)
    }

    @Test fun `a reply goes to the right people`() {
        val content = MailContent(listOf(MailContent.Part(html = "<style>p{color:red}</style><p>Lunch?</p>")))
        val reply = OutgoingMail.answer(ComposeMode.REPLY, mail, content, listOf(me), "yesterday")
        assertEquals(listOf(mail.from), reply.to)
        assertEquals(emptyList(), reply.cc)
        assertEquals("Re: Plans", reply.subject)
        assertEquals("i1", reply.identity)
        assertFalse("color:red" in reply.originalHtml!!)
        val all = OutgoingMail.answer(ComposeMode.REPLY_ALL, mail, content, listOf(me), "yesterday")
        assertEquals(listOf("Bob <bob@acme.example>", "Carol <carol@acme.example>"), all.cc)
        val list = OutgoingMail.answer(ComposeMode.REPLY, mail.copy(replyTo = listOf("list@acme.example"), subject = "RE: Plans"), content, listOf(me), "")
        assertEquals(listOf("list@acme.example") to "RE: Plans", list.to to list.subject)
        // to one's own sent mail: whom it went to
        val sent = mail.copy(mailbox = "Sent", from = "me@work.example", fromAddress = "me@work.example", to = listOf("bob@acme.example"))
        assertEquals(listOf("bob@acme.example"), OutgoingMail.answer(ComposeMode.REPLY, sent, content, listOf(me), "").to)
        val forward = OutgoingMail.answer(ComposeMode.FORWARD, mail, content, listOf(me), "yesterday")
        assertEquals(emptyList<String>() to "Fwd: Plans", forward.to to forward.subject)
        assertContains(forward.originalText!!, "Subject: Plans\n\nLunch?")
        assertNull(forward.inReplyTo)
    }

    @Test fun `an answer keeps the conversation, the names and the prefix`() {
        val content = MailContent(listOf(MailContent.Part(text = "Lunch?")))
        val out = OutgoingMail.answer(ComposeMode.REPLY, mail.copy(references = "a@x b@x", subject = "AW: Plans"), content, listOf(me), "")
        assertEquals("AW: Plans", out.subject)
        assertEquals("WG: Plans", OutgoingMail.answer(ComposeMode.FORWARD, mail.copy(subject = "WG: Plans"), content, listOf(me), "").subject)
        val text = out.copy(to = listOf("\"Roe, Rob\" <rob@x.example>", "Jörg <joerg@x.example>", "plain@x.example"),
            files = listOf(OutgoingFile("a.eml", "message/rfc822", 3) { "abc".toByteArray() })).mime(me, false).decodeToString()
        assertContains(text, "References: <a@x>\r\n <b@x>\r\n <q1@acme.example>\r\n")
        val parsed = org.apache.james.mime4j.message.DefaultMessageBuilder().parseMessage(text.byteInputStream())
        assertEquals(listOf("Roe, Rob", "Jörg", null), parsed.to.flatten().map { it.name })
        assertEquals(listOf("rob@x.example", "joerg@x.example", "plain@x.example"), parsed.to.flatten().map { it.address })
        assertFalse("message/rfc822" in text)
        assertTrue(Regex("(?m)^Message-ID: <[^@]+@${me.email.substringAfter('@')}>").containsMatchIn(text))
    }

    @Test fun `what is written is what is read`() {
        val original = MailContent(listOf(MailContent.Part(html = "<p>Lunch? <img src=\"cid:logo\"></p>")))
        val out = OutgoingMail.answer(ComposeMode.REPLY, mail, original, listOf(me), "yesterday").copy(
            body = "Ja, **gerne** 👍\n\n- eins\n- zwei", subject = "Re: Pläne für den Sommer und noch einiges mehr, das lang ist 👍",
            files = listOf(OutgoingFile("Größe \"1\".txt", "text/plain", 3) { "abc".toByteArray() }),
            inline = listOf(OutgoingFile("", "image/png", 2, "logo") { byteArrayOf(1, 2) }, OutgoingFile("", "image/png", 2, "unused") { byteArrayOf(1, 2) }),
            bcc = listOf("secret@x.example"),
        )
        val source = out.mime(me, draft = false, at = Instant.EPOCH)
        val text = source.decodeToString()
        assertTrue(source.all { it >= 0 }, "ASCII only")
        assertTrue(text.split("\r\n").all { it.length <= 78 || it.startsWith("Content-") }, text.split("\r\n").maxBy { it.length })
        assertFalse(Regex("(?<!\r)\n").containsMatchIn(text))
        assertFalse("secret" in text)
        assertFalse("unused" in text)
        assertContains(text, "In-Reply-To: <q1@acme.example>")
        assertContains(text, "Date: Thu, 1 Jan 1970 00:00:00 +0000")
        assertContains(text, "filename*=UTF-8''Gr%C3%B6%C3%9Fe%20%221%22.txt")
        val parsed = org.apache.james.mime4j.message.DefaultMessageBuilder().parseMessage(source.inputStream())
        assertEquals(out.subject, parsed.subject)
        assertEquals("Jörg Müller", parsed.from.single().name)
        assertContains(MailContent.read(source).html!!, "<strong>gerne</strong>")
        // plain words go as plain text alone
        assertFalse("text/html" in OutgoingMail(to = listOf("a@b.example"), body = "Hi\n\nBye").mime(me, false).decodeToString())
        assertEquals("Hi\n\nBye", MailContent.read(OutgoingMail(body = "Hi\n\nBye").mime(me, false)).text)
        // no header can be added through a field
        assertFalse(Regex("(?m)^Evil:").containsMatchIn(OutgoingMail(subject = "a\r\nEvil: 1", to = listOf("a@b.example\r\nEvil: 1")).mime(me, false).decodeToString()))
    }

    @Test fun `a draft is found again as it was`() {
        val original = MailContent(listOf(MailContent.Part(html = "<p>Lunch &amp; more?</p>")))
        for (mode in listOf(ComposeMode.REPLY, ComposeMode.FORWARD)) for (content in listOf(original, MailContent(listOf(MailContent.Part(text = "Lunch <now>?\n> older"))))) {
            val out = OutgoingMail.answer(mode, mail, content, listOf(me), "yesterday").copy(body = "Hi *there*\n\n1. a\n2. b", bcc = listOf("c@x.example")).named(me)
            val source = out.mime(me, draft = true)
            assertContains(source.decodeToString(), "Bcc: c@x.example")
            val kept = mail.copy(mailbox = "Drafts", messageId = "<${out.draftId}>", fromAddress = me.email, subject = out.subject, draft = DraftFields(out.bcc))
            val back = Drafts.read(kept, MailContent.read(source), listOf(me), emptyList())
            assertEquals(out.body, back.body)
            assertEquals(out.originalText, back.originalText)
            assertEquals(out.originalHtml == null, back.originalHtml == null)
            assertEquals(out.draftId, back.draftId)
            assertEquals(out.bcc, back.bcc)
        }
        // another program's, or one it changed, is its text
        val foreign = Drafts.read(mail, MailContent(listOf(MailContent.Part(html = "<div data-caley-text=\"old\">new</div>"))), listOf(me), emptyList())
        assertEquals("new" to null, foreign.body to foreign.originalText)
    }

    @Test fun `the signature is that of the address a mail goes out from`() {
        val signed = me.copy(signature = "**Jörg** \"M\"\nHere")
        val out = OutgoingMail(identity = me.id, body = "Hi").named()
        val sent = MailContent.read(out.mime(signed, false))
        assertEquals("Hi\n\nJörg \"M\"\nHere", sent.text)
        assertContains(sent.html!!, "<strong>Jörg</strong>")
        assertEquals("Hi", MailContent.read(out.mime(me, false)).text)
        assertEquals("Hi", MailContent.read(out.copy(signature = "").mime(signed, false)).text)
        // a kept draft has it apart from the text
        val kept = mail.copy(mailbox = "Drafts", messageId = "<${out.draftId}>", fromAddress = me.email)
        fun back(draft: OutgoingMail, now: Identity) = Drafts.read(kept, MailContent.read(draft.mime(signed, true)), listOf(now), emptyList()).let { it.body to it.signature }
        assertEquals("Hi" to null, back(out, signed))
        assertEquals("Hi" to signed.signature, back(out, me))
        assertEquals("Hi" to "", back(out.copy(signature = ""), signed))
    }

    @Test fun `a picture the web put into the text goes along`() {
        val cid = "1b-2@caley.local"
        val out = OutgoingMail(identity = me.id, body = "See\n\n![A boat|300](cid:$cid)\n\n![](https://x.example/a.png)", inline = listOf(OutgoingFile(cid, "image/png", 3, cid) { byteArrayOf(1, 2, 3) })).named()
        val source = out.mime(me, true).decodeToString()
        assertContains(source, "Content-ID: <$cid>")
        val content = MailContent.read(out.mime(me, true))
        assertContains(content.html!!, "<img src=\"cid:$cid\" alt=\"A boat\" width=\"300\"")
        assertEquals(setOf(cid), Html.images(content.html!!).contentIds)
        assertContains(source, "See\r\n\r\n[A boat]")
        val kept = mail.copy(mailbox = "Drafts", messageId = "<${out.draftId}>", fromAddress = me.email)
        assertEquals(out.body, Drafts.read(kept, content, listOf(me), emptyList()).body)
    }

    @Test fun `plain text as Markdown reads as that text`() {
        for (s in listOf("a *b* _c_ [d](e) <f> `g` #h", "- no list\n1. nor this\n\n# nor a heading", "> quoted\n>\n> > twice\n\nend", "a\nb\n\n\nc")) {
            val expected = s.replace(Regex("\n{3,}"), "\n\n")
            assertEquals(expected, Markdown.mail(Markdown.ofText(s)).text)
        }
    }

    @Test fun `ticks one box and nothing else`() {
        val page = "Before\n\n```\n- [ ] code\n```\n\n- [ ] one\n  - [x] two\n- [ ] three\r\n"
        assertEquals(page.replace("[x] two", "[ ] two"), Markdown.tick(page, 1, false))
        assertEquals(page.replace("[ ] three", "[x] three"), Markdown.tick(page, 2, true))
        assertNull(Markdown.tick(page, 3, true))
    }

    @Test fun `mailto and addresses`() {
        val m = assertNotNull(OutgoingMail.mailto("mailto:a@b.example,c@d.example?subject=Hi%20you&body=x%2By%0Az&cc=e@f.example"))
        assertEquals(listOf("a@b.example", "c@d.example"), m.to)
        assertEquals("Hi you", m.subject)
        assertEquals("x+y\nz", Markdown.mail(m.body).text)
        assertEquals(listOf("\"Doe, Jane\" <j@d.example>", "k@d.example"), MailAddress.split("\"Doe, Jane\" <j@d.example>, k@d.example,"))
        assertEquals("Doe, Jane", MailAddress.name("\"Doe, Jane\" <j@d.example>"))
        assertNull(MailAddress.bare("nobody"))
        assertEquals("AB", initials("Alice Mary Brennan"))
    }
}
