package app.caley.ui

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import app.caley.Look
import app.caley.Push
import app.caley.R
import app.caley.SignedIn
import kotlinx.coroutines.launch

@Composable fun SettingsScreen() {
    val caley = LocalCaley.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val look by caley.settings.look.collectAsState()
    val signedIn by caley.signedIn.collectAsState()
    val waiting by caley.offline.waiting.collectAsState()
    val user = load(caley.repo.user).value
    val blocked by caley.home.blocked.collectAsState()
    val ask = rememberHomeAccess { caley.homeAllowed() }
    var on by remember { mutableStateOf(caley.settings.notifications) }
    var sources by remember { mutableStateOf(false) }
    var leaving by remember { mutableStateOf(false) }
    val distributor = remember { Push.hasDistributor(context) }
    val switch = { value: Boolean ->
        on = value
        caley.settings.notifications = value
        caley.scope.launch { if (value) Push.follow(context.applicationContext) else Push.off(context.applicationContext) }
        Unit
    }
    val askToNotify = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted -> if (granted) switch(true) else caley.say(R.string.notifications_denied) }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.settings), back = nav::back, big = true)
        Column(Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 32.dp)) {
            Head(stringResource(R.string.appearance))
            Row(Modifier.padding(horizontal = 18.dp), Arrangement.spacedBy(8.dp)) {
                for ((l, label) in listOf(Look.PHONE to R.string.like_phone, Look.LIGHT to R.string.light, Look.DARK to R.string.dark)) FilterChip(look == l, { caley.settings.setLook(l) }, { Text(stringResource(label)) })
            }
            Head(stringResource(R.string.notifications))
            Row(
                Modifier.fillMaxWidth().toggleable(on, enabled = distributor || on, role = Role.Switch) { if (it && Build.VERSION.SDK_INT >= 33) askToNotify.launch(Manifest.permission.POST_NOTIFICATIONS) else switch(it) }.heightIn(min = 60.dp).padding(horizontal = 18.dp, vertical = 8.dp),
                Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.notify), style = MaterialTheme.typography.bodyLarge)
                    Text(stringResource(if (distributor) R.string.notify_text else R.string.notify_needs), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Switch(on, null, enabled = distributor || on)
            }
            Head(stringResource(R.string.mail))
            LinkRow(Icons.Image, stringResource(R.string.image_sources), stringResource(R.string.image_sources_settings)) { sources = true }
            Head(stringResource(R.string.account))
            LinkRow(Icons.Person, user?.displayName.orEmpty(), caley.settings.server) {}
            LinkRow(Icons.Lock, stringResource(R.string.encryption), stringResource(R.string.encryption_text)) { nav.encryption() }
            LinkRow(Icons.Open, stringResource(R.string.web_settings), stringResource(R.string.web_settings_text)) { nav.browse(caley.settings.server + "/settings/") }
            if (blocked) Note(Icons.Warn, stringResource(R.string.home_text), warn = true, action = stringResource(R.string.home_allow) to ask)
            if (signedIn == SignedIn.AGAIN) Note(Icons.Warn, stringResource(R.string.again_title), warn = true)
            LinkRow(Icons.Out, stringResource(R.string.sign_out)) { leaving = true }
            Text("Caley ${app.caley.BuildConfig.VERSION_NAME}", Modifier.padding(18.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    if (sources) ImageSources(null) { sources = false }
    if (leaving) AlertDialog(
        { leaving = false }, title = { Text(stringResource(R.string.sign_out)) }, text = { Text(stringResource(if (waiting.isEmpty()) R.string.sign_out_text else R.string.sign_out_waiting)) },
        confirmButton = { TextButton({ leaving = false; caley.scope.launch { caley.signOut() } }) { Text(stringResource(R.string.sign_out)) } },
        dismissButton = { TextButton({ leaving = false }) { Text(stringResource(R.string.cancel)) } },
    )
}
