package app.caley

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/**
 * Where the launcher's shortcuts, mail links and the files opened or shared to the app arrive (AndroidManifest.xml),
 * passed on to MainActivity, never started there directly. Android starts a static shortcut with
 * FLAG_ACTIVITY_CLEAR_TASK (and another app may send a link or a file with it): on MainActivity's task that destroys
 * the running MainActivity and makes a new one in the same process, and Tauri, its only window destroyed (not for a
 * configuration change), ends the process: the app closed as it opened, and opened normally the next time. Here the
 * clearing flags clear only this activity's own task (`taskAffinity=""`); MainActivity gets the intent as an
 * opened app does: onNewIntent while it runs, else a start.
 */
class Opener : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    val forward = Intent(intent).setClass(this, MainActivity::class.java)
    forward.flags = Intent.FLAG_ACTIVITY_NEW_TASK or (intent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION)
    runCatching { startActivity(forward) }
    finish()
  }
}
