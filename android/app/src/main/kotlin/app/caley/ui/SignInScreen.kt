package app.caley.ui

import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.caley.Entering
import app.caley.R
import app.caley.core.SignInError.Why

fun why(why: Why) = when (why) {
    Why.ADDRESS -> R.string.signin_address
    Why.UNREACHABLE -> R.string.signin_unreachable
    Why.NOT_CALEY -> R.string.signin_not_caley
    Why.PROXY -> R.string.signin_proxy
    Why.NOT_SET_UP -> R.string.signin_not_set_up
    Why.PROVIDER -> R.string.signin_provider
    Why.REFUSED -> R.string.signin_refused
    Why.CANCELLED -> R.string.signin_cancelled
    Why.HOME -> R.string.home_text
}

@Composable fun SignInScreen() {
    val caley = LocalCaley.current
    val context = LocalContext.current
    var address by rememberSaveable { mutableStateOf(caley.settings.server) }
    val state by caley.entering.collectAsState()
    val go = { caley.enterAt(address) { url -> open(context, url) } }
    val ask = rememberHomeAccess { go() }
    val home = (state as? Entering.Failed)?.why == Why.HOME
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().imePadding().verticalScroll(rememberScrollState()).padding(horizontal = 28.dp, vertical = 48.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally,
    ) {
        Image(painterResource(R.drawable.logo), null, Modifier.padding(top = 32.dp).size(88.dp))
        Text(stringResource(R.string.signin_title), style = MaterialTheme.typography.headlineMedium, textAlign = TextAlign.Center)
        Text(stringResource(R.string.signin_text), style = MaterialTheme.typography.bodyLarge, textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
        OutlinedTextField(
            address, { address = it; if (home) caley.entering.value = Entering.Idle }, Modifier.fillMaxWidth().padding(top = 12.dp), label = { Text(stringResource(R.string.signin_server)) }, placeholder = { Text("caley.example.com") },
            singleLine = true, isError = state is Entering.Failed,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false), keyboardActions = KeyboardActions(onGo = { go() }),
        )
        (state as? Entering.Failed)?.let { Text(stringResource(why(it.why)), Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
        Button({ if (home) ask() else go() }, Modifier.fillMaxWidth().height(56.dp), enabled = address.isNotBlank() && state !is Entering.Busy) {
            if (state is Entering.Busy) CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp) else Text(stringResource(if (home) R.string.home_allow else R.string.signin_go), style = MaterialTheme.typography.titleMedium)
        }
        Text(stringResource(R.string.signin_once), style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The sign-in ran out: what the phone has stays readable, and what waits is sent afterwards. */
@Composable fun SignInAgain() {
    val caley = LocalCaley.current
    val context = LocalContext.current
    val state by caley.entering.collectAsState()
    var later by rememberSaveable { mutableStateOf(false) }
    val go = { caley.enterAt(caley.settings.server) { open(context, it) } }
    val ask = rememberHomeAccess { go() }
    val home = (state as? Entering.Failed)?.why == Why.HOME
    if (later) return
    AlertDialog(
        { later = true },
        title = { Text(stringResource(R.string.again_title)) },
        text = { Text((state as? Entering.Failed)?.let { stringResource(why(it.why)) } ?: stringResource(R.string.again_text)) },
        confirmButton = { TextButton({ if (home) ask() else go() }, enabled = state !is Entering.Busy) { Text(stringResource(if (home) R.string.home_allow else R.string.signin_go)) } },
        dismissButton = { TextButton({ later = true }) { Text(stringResource(R.string.later)) } },
    )
}

/** The sign-in belongs in the phone's browser: it knows the passkeys, and the app never sees them. */
private fun open(context: android.content.Context, url: String): Boolean = try {
    CustomTabsIntent.Builder().build().launchUrl(context, Uri.parse(url))
    true
} catch (_: ActivityNotFoundException) {
    false
}
