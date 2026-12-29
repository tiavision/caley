package app.caley

import app.caley.core.Client
import app.caley.core.Identities
import app.caley.core.MailList
import app.caley.core.MailRef
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.RequestBody.Companion.toRequestBody

/** A long newsletter on the demo server, once: tables in tables, a stylesheet, hundreds of images of three sources. */
object Newsletter {
    const val SUBJECT = "Our long newsletter"
    val sources = (0..2).map { "https://img$it.shop.example" }

    private fun html(rows: Int = 60): String {
        val css = (0 until 150).joinToString("\n") { ".c$it, td.c$it a { padding: ${it % 20}px !important }" }
        val row = { i: Int ->
            "<tr><td class=\"c$i\" align=\"center\" style=\"padding:10px 20px;font-family:Arial,sans-serif;font-size:14px;color:#333333\"><table width=\"600\" cellpadding=\"0\" cellspacing=\"0\" style=\"width:600px\"><tr>" +
                sources.withIndex().joinToString("") { (j, from) ->
                    "<td width=\"200\" valign=\"top\" style=\"padding:8px;border:1px solid #dddddd\"><a href=\"https://shop.example/click?u=${"abcdef0123456789".repeat(12)}&amp;id=$i$j\"><img src=\"$from/p/$i-$j.jpg?w=400\" width=\"180\" height=\"180\" alt=\"Product $i.$j\" style=\"display:block;border:0\"></a>" +
                        "<p style=\"margin:8px 0\"><strong>Product $i.$j</strong><br><span style=\"color:#999999;font-size:12px\">A description that goes on for a while, as they do in newsletters</span></p></td>"
                } + "</tr></table></td></tr>"
        }
        return "<!DOCTYPE html><html><head><style>$css</style></head><body bgcolor=\"#f4f4f4\"><table width=\"100%\"><tr><td bgcolor=\"#ff00ff\" height=\"200\">&nbsp;</td></tr>${(0 until rows).joinToString("") { row(it) }}</table></body></html>"
    }

    /** Kept as a draft, the one way a mail gets onto a demo server, which receives and moves nothing. */
    suspend fun put(client: Client): MailRef {
        suspend fun list() = client.read<MailList>(client.url("/api/email/messages", "account_id" to "demo-work", "mailbox" to "Drafts")).messages.firstOrNull { it.subject == SUBJECT }?.ref
        list()?.let { return it }
        val identities = client.url("/api/email/identities")
        if (client.read<Identities>(identities).identities.isEmpty()) client.send("POST", client.url("/api/email/identity"), buildJsonObject { put("account_id", "demo-work"); put("name", "Demo"); put("email", "demo@work.example"); put("is_default", true) })
        val identity = client.read<Identities>(identities).identities.first().id
        val mime = "Date: ${java.time.format.DateTimeFormatter.RFC_1123_DATE_TIME.format(java.time.ZonedDateTime.now())}\r\nMessage-ID: <newsletter@test.example>\r\nFrom: The shop <demo@work.example>\r\nTo: demo@work.example\r\nSubject: $SUBJECT\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n${html()}"
        client.send("POST", client.url("/api/email/draft"), MultipartBody.Builder().setType(MultipartBody.FORM).addFormDataPart("identity_id", identity).addFormDataPart("raw_mime", "m.eml", mime.toRequestBody("message/rfc822".toMediaType())).build())
        return list()!!
    }
}
