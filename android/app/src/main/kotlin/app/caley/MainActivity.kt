package app.caley

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import app.caley.core.Markdown
import app.caley.core.OutgoingMail
import app.caley.core.SignIn
import app.caley.core.Target
import app.caley.ui.Root
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) take(intent)
        // (here, so that they are in the phone's language: a new one makes the activity anew)
        caley.scope.launch { Shortcut.offer(this@MainActivity) }
        setContent { Root(caley) }
    }

    override fun onResume() { super.onResume(); caley.encryption.activity = this }
    override fun onDestroy() { if (caley.encryption.activity === this) caley.encryption.activity = null; super.onDestroy() }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    /** What the app is opened with. Any app can send these, so none does anything but show a screen. */
    private fun take(intent: Intent) {
        val data = intent.dataString
        if (data != null && data.startsWith(SignIn.REDIRECT)) return caley.cameBack(data)
        val server = caley.keys.tokens?.server ?: return
        val opening = when (intent.action) {
            Shortcut.ACTION -> Shortcut.of(intent)?.let { Opening.Go(it) }
            Intent.ACTION_VIEW -> {
                val link = intent.getStringExtra(LINK)
                // a notification's link is a path of the server; another site's is not for this door
                if (link != null) Target.of(link, server)?.takeIf { it !is Target.Web }?.let { Opening.To(it) } else data?.let { OutgoingMail.mailto(it) }?.let { Opening.Write(it) }
            }
            Intent.ACTION_SENDTO -> data?.let { OutgoingMail.mailto(it) }?.let { Opening.Write(it) }
            Intent.ACTION_SEND -> intent.getStringExtra(Intent.EXTRA_TEXT)?.let {
                Opening.Write(OutgoingMail(subject = intent.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty(), body = Markdown.ofText(it)))
            }
            else -> null
        } ?: return
        caley.openings.trySend(opening)
    }

    companion object { const val LINK = "app.caley.link" }
}
