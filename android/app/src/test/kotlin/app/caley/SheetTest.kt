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
import app.caley.ui.Sheet
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** A tap beside a sheet closes it, unless something is written in it. */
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
}
