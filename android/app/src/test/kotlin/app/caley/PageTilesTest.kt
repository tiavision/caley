package app.caley

import android.graphics.Bitmap
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import app.caley.ui.CaleyTheme
import app.caley.ui.PageRow
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File

/** What stands beside wiki pages, with pictures in build/screens. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w360dp-h800dp-xhdpi")
class PageTilesTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun show(name: String, look: Look) {
        val titles = listOf("🍳 Rezepte", "Kontakte", "🏝️ Urlaub", "Jobsuche", "Wohnung", "Gesundheit", "🎲 Spiele", "Buchempfehlungen", "Packliste", "Bergmann", "2027", "…")
        rule.setContent { CaleyTheme(look) { Surface(Modifier.fillMaxSize()) { Column { for (t in titles) PageRow(t) {} } } } }
        // the emoji stands in the tile, not in the title as well; the tile says nothing to a screen reader
        rule.onNodeWithText("Rezepte").assertExists()
        rule.onAllNodesWithText("🍳", substring = true).assertCountEquals(0)
        rule.onNodeWithText("B").assertDoesNotExist()
        val picture = rule.runOnUiThread { val v = rule.activity.window.decorView; Bitmap.createBitmap(v.width, v.height, Bitmap.Config.ARGB_8888).also { v.draw(android.graphics.Canvas(it)) } }
        File("build/screens").mkdirs()
        File("build/screens/$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test fun light() = show("page-tiles", Look.LIGHT)
    @Test @Config(fontScale = 1.5f) fun dark_and_large() = show("page-tiles-dark", Look.DARK)
}
