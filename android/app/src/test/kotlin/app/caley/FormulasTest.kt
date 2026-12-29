package app.caley

import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import app.caley.core.Markdown
import app.caley.core.Repository
import app.caley.ui.CaleyTheme
import app.caley.ui.LocalCaley
import app.caley.ui.MarkdownView
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

/** A page's formulas as the app draws them, laid out before (formulas.json: what frontend/app-formula answers for formulas.md), with pictures in build/screens. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w390dp-h1500dp-xhdpi")
class FormulasTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun show(name: String, look: Look) {
        val caley = (rule.activity.application as CaleyApp).caley
        fun read(file: String) = javaClass.getResource("/$file")!!.readText()
        val page = read("formulas.md")
        runBlocking { caley.offline.note(Repository.formulasKey(Markdown.formulas(Markdown.parsePage(page))), read("formulas.json")) }
        rule.setContent {
            CompositionLocalProvider(LocalCaley provides caley) {
                CaleyTheme(look) { Surface(Modifier.fillMaxSize()) { MarkdownView(page, Modifier.padding(horizontal = 20.dp, vertical = 10.dp), {}, formulas = true) } }
            }
        }
        rule.waitUntil(10_000) { rule.onAllNodes(hasText("unknown variable: foo", substring = true)).fetchSemanticsNodes().isNotEmpty() }
        val picture = rule.runOnUiThread { val v = rule.activity.window.decorView; Bitmap.createBitmap(v.width, v.height, Bitmap.Config.ARGB_8888).also { v.draw(android.graphics.Canvas(it)) } }
        File("build/screens").mkdirs()
        File("build/screens/$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
        rule.onNodeWithContentDescription("sum_(i=1)^n i = (n(n+1))/2").assertExists()
        // what is read out and copied is the formula's text
        rule.onNodeWithText("(a+b)/c", substring = true).assertExists()
        rule.onNodeWithText("It costs $5 and $10.", substring = true).assertExists()
        // the red words of a formula
        assertTrue((0 until picture.height step 2).any { y -> (0 until picture.width step 2).any { x -> picture.getPixel(x, y) == 0xFFFF4136.toInt() } })
    }

    @Test fun light() = show("formulas", Look.LIGHT)
    @Test @Config(qualifiers = "+w360dp", fontScale = 1.5f) fun dark_and_large() = show("formulas-dark", Look.DARK)
}
