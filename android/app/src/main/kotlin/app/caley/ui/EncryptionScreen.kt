package app.caley.ui

import android.content.ActivityNotFoundException
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.caley.EncryptionError
import app.caley.NotUnlocked
import app.caley.PasskeyStore
import app.caley.R
import app.caley.core.HttpError
import app.caley.core.SignedOut
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.io.IOException

/** Runs a step of the vault or of a mail in it; what went wrong in words, or null. */
@Composable internal fun rememberAttempt(): suspend (suspend () -> Unit) -> String? {
    val resources = LocalResources.current
    val caley = LocalCaley.current
    return { step ->
        try {
            step()
            null
        } catch (_: NotUnlocked) {
            resources.getString(R.string.vault_refused)
        } catch (e: EncryptionError) {
            e.message
        } catch (_: IOException) {
            resources.getString(R.string.needs_connection)
        } catch (_: HttpError) {
            resources.getString(R.string.server_trouble)
        } catch (_: SignedOut) {
            caley.signedIn.value = app.caley.SignedIn.AGAIN
            resources.getString(R.string.again_title)
        }
    }
}

/** What stands in the place of something: a sign, a sentence, one thing to do. */
@Composable internal fun Ask(icon: ImageVector, text: String, label: String? = null, enabled: Boolean = true, act: () -> Unit = {}) = Column(
    Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 36.dp), Arrangement.spacedBy(18.dp), Alignment.CenterHorizontally,
) {
    Icon(icon, null, Modifier.size(36.dp), tint = MaterialTheme.colorScheme.primary)
    Text(text, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyLarge)
    if (label != null) Button(act, enabled = enabled) { Text(label) }
}

/** While it is on the screen, what is there is in no picture of the app the phone keeps for its list of apps. */
@Composable internal fun Unseen() {
    if (Build.VERSION.SDK_INT < 33) return
    val activity = LocalCaley.current.encryption.activity ?: return
    DisposableEffect(activity) {
        if (unseen++ == 0) activity.setRecentsScreenshotEnabled(false)
        onDispose { if (--unseen == 0) activity.setRecentsScreenshotEnabled(true) }
    }
}
private var unseen = 0

/** This phone and the vault: letting it in, once, with a browser that has the vault open. */
@Composable fun EncryptionScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val vault by caley.encryption.state.collectAsState()
    val attempt = rememberAttempt()
    var problem by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var again by remember { mutableIntStateOf(0) }
    val run = { step: suspend () -> Unit -> if (!busy) nav.scope.launch { busy = true; problem = attempt(step); busy = false }; Unit }
    LaunchedEffect(again) { problem = attempt { caley.encryption.refresh() } }
    // (the server says when the browser has let it in; asked for as well, in case that was missed)
    LaunchedEffect(vault?.waiting?.isNotEmpty() == true) { while (caley.encryption.state.value?.waiting?.isNotEmpty() == true) { delay(4000); caley.encryption.look() } }
    val browser = { nav.browse(caley.settings.server + "/settings/?tab=encryption") }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.encryption), back = nav::back, big = true)
        Column(Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 32.dp)) {
            val v = vault
            problem?.let { Note(Icons.Warn, it, warn = true, action = if (v == null) stringResource(R.string.try_again) to { again++ } else null) }
            when {
                !caley.encryption.supported -> Ask(Icons.Lock, stringResource(R.string.vault_old_phone), stringResource(R.string.open_in_browser), act = browser)
                v == null -> if (problem == null) Busy()
                !v.exists -> Ask(Icons.Lock, stringResource(R.string.vault_none), stringResource(R.string.open_in_browser), act = browser)
                v.waiting.isNotEmpty() -> {
                    Ask(Icons.Shield, stringResource(R.string.vault_waiting))
                    Text(v.waiting, Modifier.fillMaxWidth().padding(horizontal = 24.dp), textAlign = TextAlign.Center, style = MaterialTheme.typography.headlineMedium)
                    Text(stringResource(R.string.vault_compare), Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 24.dp), textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                !v.member -> {
                    // (looked at anew when one comes back from the phone's settings)
                    var locks by remember { mutableStateOf(PasskeyStore.locks(context)) }
                    androidx.lifecycle.compose.LifecycleResumeEffect(Unit) { locks = PasskeyStore.locks(context); onPauseOrDispose { } }
                    if (locks) Ask(Icons.Finger, stringResource(R.string.vault_join_text), stringResource(R.string.vault_join), !busy) { run { caley.encryption.join() } }
                    else Ask(Icons.Finger, stringResource(R.string.vault_no_lock), stringResource(R.string.open_settings)) { try { context.startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS)) } catch (_: ActivityNotFoundException) { } }
                }
                else -> {
                    if (v.unlocked) Ask(Icons.Unlock, stringResource(R.string.vault_open), stringResource(R.string.vault_lock)) { run { caley.encryption.lock() } }
                    else Ask(Icons.Lock, stringResource(R.string.vault_locked), stringResource(R.string.vault_unlock_button), !busy) { run { caley.encryption.unlock() } }
                    Head(stringResource(R.string.vault_keys))
                    for (k in v.keys) LinkRow(Icons.Person, k) { }
                    LinkRow(Icons.Open, stringResource(R.string.vault_web), stringResource(R.string.vault_web_text), onClick = browser)
                }
            }
        }
    }
}
