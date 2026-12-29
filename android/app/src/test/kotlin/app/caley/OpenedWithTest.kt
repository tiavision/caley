package app.caley

import android.content.Intent
import android.net.Uri
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

/** What Android offers Caley for, by its manifest. */
@RunWith(RobolectricTestRunner::class)
class OpenedWithTest {
    private fun offered(i: Intent) = RuntimeEnvironment.getApplication().packageManager.queryIntentActivities(i.addCategory(Intent.CATEGORY_DEFAULT), 0).any { it.activityInfo.name == MainActivity::class.java.name }
    private fun view(type: String) = offered(Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse("content://other.app/1"), type))

    @Test fun mail() {
        assertEquals(true, offered(Intent(Intent.ACTION_SENDTO, Uri.parse("mailto:"))))
        assertEquals(true, offered(Intent(Intent.ACTION_VIEW, Uri.parse("mailto:a@b.example")).addCategory(Intent.CATEGORY_BROWSABLE)))
        assertEquals(true, offered(Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_APP_EMAIL)))
        for (type in listOf("text/plain", "image/jpeg", "application/pdf", "message/rfc822", "*/*")) for (action in listOf(Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE)) assertEquals(type, true, offered(Intent(action).setType(type)))
    }

    @Test fun files() {
        for (type in listOf("text/calendar", "application/ics", "text/x-vcard", "text/vcard")) assertEquals(type, true, view(type))
        for (type in listOf("application/pdf", "text/plain")) assertEquals(type, false, view(type))
    }
}
