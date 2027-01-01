package app.caley

import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.click
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.swipeDown
import org.robolectric.shadows.ShadowDialog
import androidx.activity.ComponentDialog
import app.caley.ui.Sheet
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A tap beside a sheet closes it, unless something is written in it; Back and a swipe down ask before that is lost. */
@RunWith(RobolectricTestRunner::class)
class SheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun openAfterTapBeside(stays: Boolean): Boolean {
        var open by mutableStateOf(true)
        rule.setContent { if (open) Sheet("A sheet", close = { open = false }, stays = stays) { Text("In it") } }
        rule.waitForIdle()
        rule.onAllNodes(isRoot()).onLast().performTouchInput { click(Offset(width / 2f, 20f)) }
        rule.waitForIdle()
        return open
    }

    @Test fun `one that is only looked at closes`() = assertEquals(false, openAfterTapBeside(stays = false))

    @Test fun `one that is written in stays`() = assertEquals(true, openAfterTapBeside(stays = true))

    private fun leaving(unsaved: Boolean, leave: () -> Unit): () -> Boolean {
        var open by mutableStateOf(true)
        var written by mutableStateOf(false)
        rule.setContent { if (open) Sheet("A sheet", close = { open = false }, stays = true, unsaved = written) { Text("In it") } }
        rule.waitForIdle()
        written = unsaved
        rule.waitForIdle()
        leave()
        rule.waitForIdle()
        return { rule.waitForIdle(); open }
    }

    private fun asks(leave: () -> Unit) {
        val open = leaving(true, leave)
        rule.onNodeWithText("Discard what you entered?").assertExists()
        rule.onNodeWithText("Keep editing").performClick()
        assertEquals(true, open())
        rule.onNodeWithText("In it").assertIsDisplayed()
        rule.onNodeWithText("Discard what you entered?").assertDoesNotExist()
        leave()
        rule.onNodeWithText("Discard").performClick()
        assertEquals(false, open())
    }

    /** the sheet is a dialog of its own, with a Back of its own */
    private fun back() = rule.runOnUiThread { (ShadowDialog.getShownDialogs().last { it.isShowing } as ComponentDialog).onBackPressedDispatcher.onBackPressed() }
    private fun swipe() { rule.onNodeWithText("A sheet").performTouchInput { swipeDown(startY = centerY, endY = centerY + 2000f, durationMillis = 200) } }

    @Test fun `back asks before something is lost`() = asks(::back)
    @Test fun `a swipe down asks before something is lost`() = asks(::swipe)
    @Test fun `back closes when nothing was written`() = assertEquals(false, leaving(false, ::back)())
    @Test fun `a swipe down closes when nothing was written`() = assertEquals(false, leaving(false, ::swipe)())
}
