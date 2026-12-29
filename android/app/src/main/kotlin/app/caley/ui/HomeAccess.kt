package app.caley.ui

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.res.stringResource
import app.caley.HomeNetwork
import app.caley.R

/** Asks Android for the way to a server at home; where Android no longer asks the user, its page for the app opens. */
@Composable fun rememberHomeAccess(allowed: () -> Unit): () -> Unit {
    val caley = LocalCaley.current
    val activity = LocalActivity.current
    // whether Android would show its question
    var before by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val asked = caley.settings.askedHome
        caley.settings.askedHome = true
        if (granted) allowed()
        else if (asked && !before && activity?.shouldShowRequestPermissionRationale(HomeNetwork.PERMISSION) == false)
            activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", activity.packageName, null)))
    }
    return {
        before = activity?.shouldShowRequestPermissionRationale(HomeNetwork.PERMISSION) == true
        ask.launch(HomeNetwork.PERMISSION)
    }
}

/** Signed in, and the server is in the network the phone is in: asked once; later it stands in the settings. */
@Composable fun HomeAccess() {
    val caley = LocalCaley.current
    val blocked by caley.home.blocked.collectAsState()
    var later by remember { mutableStateOf(caley.settings.homeLater) }
    val ask = rememberHomeAccess { caley.homeAllowed() }
    if (!blocked || later) return
    val close = { later = true; caley.settings.homeLater = true }
    AlertDialog(
        close, title = { Text(stringResource(R.string.home_title)) }, text = { Text(stringResource(R.string.home_text)) },
        confirmButton = { TextButton({ close(); ask() }) { Text(stringResource(R.string.home_allow)) } },
        dismissButton = { TextButton(close) { Text(stringResource(R.string.later)) } },
    )
}
