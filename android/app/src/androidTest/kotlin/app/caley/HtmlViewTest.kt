package app.caley

import android.graphics.Bitmap
import android.graphics.Color
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import app.caley.core.Drawing
import app.caley.core.MailRef
import app.caley.ui.CaleyTheme
import app.caley.ui.HtmlView
import app.caley.ui.LocalCaley
import app.caley.ui.Picture
import org.junit.Assert.assertEquals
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
    private fun show(name: String, html: String, dark: Boolean = false) = show(name, dark) { lost -> HtmlView(MailRef("a", "INBOX", 1), html, emptySet(), emptyMap(), { _, _ -> }, lost = lost) }

    private fun show(name: String, dark: Boolean, content: @Composable (lost: () -> Unit) -> Unit): Pair<Bitmap, Float> {
        val app = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext as CaleyApp
        var height = 0
        var lost = false
        rule.setContent {
            CompositionLocalProvider(LocalCaley provides app.caley) {
                CaleyTheme(if (dark) Look.DARK else Look.LIGHT) {
                    androidx.compose.material3.Surface(Modifier.fillMaxSize()) {
                        Column(Modifier.verticalScroll(rememberScrollState())) {
                            Box(Modifier.onSizeChanged { height = it.height }) { content { lost = true } }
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

    // (the phone itself is light here: the app's own setting decides)
    private val both = "<style>body{background:#fff;color:#000}@media (prefers-color-scheme: dark){body{background:#101010!important;color:#fff!important}}</style>"
    private val long = "<p>A letter long enough to be seen on the screen of a phone, whatever its colours are.</p>".repeat(4)

    @Test fun a_mail_with_rules_for_a_dark_page_follows_them() {
        val (picture, _) = show("dark-rules", "<head><meta name=\"color-scheme\" content=\"light dark\">$both</head><body>$long</body>", dark = true)
        assertTrue(picture.count { Color.luminance(it) > 0.6 } in 51 until picture.count { Color.luminance(it) < 0.1 })
    }

    @Test fun and_keeps_its_light_colours_on_a_light_phone() {
        val (picture, _) = show("light-rules", "<head>$both</head><body>$long</body>")
        assertTrue(picture.count { Color.luminance(it) < 0.1 } in 51 until picture.count { Color.luminance(it) > 0.6 })
    }

    @Test fun black_text_that_only_claims_to_work_on_a_dark_page_gets_a_light_one() {
        val (picture, height) = show("dark-claim", "<head><meta name=\"color-scheme\" content=\"light dark\"></head><body><div style=\"color:#000\">$long$long</div></body>", dark = true)
        // the mail's own area is white, with its text on it
        val white = picture.count { Color.luminance(it) > 0.9 }
        assertTrue("$white, $height dp", white * 16 > picture.width * height * rule.density.density / 2)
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

    @Test fun a_link_that_claims_another_site_is_told_with_what_it_claims() {
        var tapped: Pair<String, String?>? = null
        show("link", false) { lost ->
            HtmlView(MailRef("a", "INBOX", 1), "<a href=\"https://evil.example/x\" style=\"display:block;height:200px\">https://bank.example/login</a>", emptySet(), emptyMap(), { url, says -> tapped = url to says }, lost = lost)
        }
        rule.onRoot().performTouchInput { click(Offset(centerX, 100.dp.toPx())) }
        rule.waitUntil(20_000) { tapped != null }
        assertEquals("https://evil.example/x" to "bank.example", tapped)
    }

    @Test fun a_diagram_is_drawn() {
        // what caley-d2 made of "Phone -> Caley: asks\nCaley -> Mail server: reads"
        val svg = InstrumentationRegistry.getInstrumentation().context.assets.open("diagram.svg").use { it.readBytes().decodeToString() }
        val size = Drawing(svg).size!!
        val (picture, _) = show("diagram", true) { lost -> Picture(svg, false, Modifier.fillMaxWidth().aspectRatio(size.first / size.second), lost) }
        // (its violet arrows: nothing else on the screen has a colour)
        assertTrue(picture.count { Color.blue(it) > 200 && Color.green(it) < 180 } > 20)
    }
}
