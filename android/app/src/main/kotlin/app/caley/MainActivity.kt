package app.caley

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.content.IntentCompat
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
        // (opened again from the list of recent apps: that was done then)
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        val data = intent.dataString
        if (data != null && data.startsWith(SignIn.REDIRECT)) return caley.cameBack(data)
        val server = caley.keys.tokens?.server ?: return
        when (intent.action) {
            Shortcut.ACTION -> Shortcut.of(intent)?.let { caley.openings.trySend(Opening.Go(it)) }
            Intent.ACTION_VIEW -> {
                val link = intent.getStringExtra(LINK)
                val file = intent.data?.takeIf { it.scheme == "content" }
                // a notification's link is a path of the server; another site's is not for this door
                if (link != null) Target.of(link, server)?.takeIf { it !is Target.Web }?.let { caley.openings.trySend(Opening.To(it)) }
                else if (file != null) caley.openFile(file, intent.type)
                else mailto(data, intent)
            }
            Intent.ACTION_SENDTO -> mailto(data, intent)
            Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE -> {
                val files = when (intent.action) {
                    Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
                    else -> IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
                }.take(MOST_FILES)
                val mail = Opening.Write(asked(OutgoingMail(), intent), files)
                // one contact or invitation may be meant for the app itself: it asks. Not when it says whom to write to
                if (files.size == 1 && mail.mail.to.isEmpty()) caley.openFile(files[0], intent.type, mail)
                else if (files.isNotEmpty() || !mail.mail.isEmpty) caley.openings.trySend(mail)
            }
        }
    }

    private fun mailto(link: String?, intent: Intent) { link?.let { OutgoingMail.mailto(it) }?.let { caley.openings.trySend(Opening.Write(asked(it, intent))) } }

    /** a mail with what the intent says beside its link: many apps give an address, a subject or a text only so */
    private fun asked(mail: OutgoingMail, intent: Intent): OutgoingMail {
        fun people(name: String) = intent.getStringArrayExtra(name)?.toList() ?: listOfNotNull(intent.getStringExtra(name))
        fun text(name: String) = intent.getCharSequenceExtra(name)?.toString().orEmpty()
        return mail.with(people(Intent.EXTRA_EMAIL), people(Intent.EXTRA_CC), people(Intent.EXTRA_BCC), text(Intent.EXTRA_SUBJECT), text(Intent.EXTRA_TEXT))
    }

    companion object {
        const val LINK = "app.caley.link"
        private const val MOST_FILES = 50
    }
}
