package app.caley

import android.graphics.Bitmap
import android.graphics.Color
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.test.platform.app.InstrumentationRegistry
import app.caley.core.MailRef
import app.caley.ui.CaleyTheme
import app.caley.ui.HtmlView
import app.caley.ui.LocalCaley
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.io.File

/**
 * A mail's HTML in the phone's own web view, which Robolectric does not have: on a phone or an emulator
 * (`./gradlew :app:connectedDebugAndroidTest`; the App workflow runs it). The pictures are in the test's additional output.
 */
class HtmlViewTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    /** the picture of the screen, and how high the mail is there, in dp */
    private fun show(name: String, html: String, dark: Boolean = false): Pair<Bitmap, Float> {
        val app = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext as CaleyApp
        var height = 0
        var lost = false
        rule.setContent {
            CompositionLocalProvider(LocalCaley provides app.caley) {
                CaleyTheme(if (dark) Look.DARK else Look.LIGHT) {
                    androidx.compose.material3.Surface(Modifier.fillMaxSize()) {
                        Column(Modifier.verticalScroll(rememberScrollState())) {
                            Box(Modifier.onSizeChanged { height = it.height }) { HtmlView(MailRef("a", "INBOX", 1), html, emptySet(), {}) { lost = true } }
                            Text("The end")
                        }
                    }
                }
            }
        }
        // the page is drawn by a process of its own: wait until its height has settled
        var before = -1
        rule.waitUntil(60_000) { Thread.sleep(1500); (height > 100 && height == before).also { before = height } }
        assertTrue(!lost)
        val picture = InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
        val to = InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")?.let(::File) ?: app.getExternalFilesDir(null)!!
        to.mkdirs()
        File(to, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
        return picture to height / rule.density.density
    }

    private fun Bitmap.count(test: (Int) -> Boolean): Int {
        val soft = copy(Bitmap.Config.ARGB_8888, false)
        var n = 0
        for (x in 0 until soft.width step 4) for (y in 0 until soft.height step 4) if (test(soft.getPixel(x, y))) n++
        return n
    }

    @Test fun a_letter_is_as_high_as_its_text() {
        val (_, height) = show("letter", "<p>Hi,</p>" + "<p>A paragraph of a letter that is long enough to need a second line on a phone.</p>".repeat(4) + "<p>Bob</p>")
        assertTrue("$height dp", height in 250f..600f)
    }

    @Test fun a_letter_is_light_on_a_dark_phone() {
        val (picture, _) = show("dark", "<p>Hi, a letter without colours of its own, long enough to be seen.</p>".repeat(3), dark = true)
        assertTrue(picture.count { Color.luminance(it) > 0.6 } > 50)
        assertTrue(picture.count { Color.luminance(it) > 0.6 } < picture.count { Color.luminance(it) < 0.1 })
    }

    @Test fun a_wide_newsletter_fits_the_phone() {
        val row = "<tr><td width=\"300\" bgcolor=\"#ffffff\">Left column of the newsletter</td><td width=\"300\" bgcolor=\"#cc0000\" style=\"color:#fff\">Right</td></tr>"
        val (picture, height) = show("newsletter", "<table width=\"600\" cellpadding=\"20\">${row.repeat(6)}</table>")
        assertTrue("$height dp", height < 700)
        // the right column is on the screen, whole
        val red = { c: Int -> Color.red(c) > 170 && Color.green(c) < 60 && Color.blue(c) < 60 }
        val soft = picture.copy(Bitmap.Config.ARGB_8888, false)
        val across = (0 until soft.width).filter { x -> (0 until soft.height step 6).any { red(soft.getPixel(x, it)) } }
        assertTrue("${across.firstOrNull()}..${across.lastOrNull()} of ${soft.width}", across.isNotEmpty() && across.last() < soft.width - 8 && across.last() - across.first() > soft.width / 4)
    }
}
