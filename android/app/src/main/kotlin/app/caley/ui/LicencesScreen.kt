package app.caley.ui

import android.content.res.AssetManager
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import app.caley.R
import app.caley.core.Licence
import app.caley.core.licences
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The lists of what is in the app: its own libraries, those of the web pages in it, and what neither names. */
private val lists = listOf("licences/libraries", "licences/more", "diagram/licences", "formula/licences", "mail/licences", "vault/licences").map { "$it.json" }

private fun AssetManager.text(name: String) = open(name).use { it.reader().readText() }

/** The licences of others' work in the app; a tap shows one's text. */
@Composable fun LicencesScreen() {
    val nav = LocalNav.current
    val assets = LocalContext.current.assets
    val all by produceState(emptyList<Licence>()) { value = withContext(Dispatchers.IO) { licences(lists.map(assets::text), assets.text("licences/apache-2.0.txt")) } }
    var open by rememberSaveable { mutableStateOf("") }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.licences), back = nav::back)
        LazyColumn(Modifier.navigationBarsPadding()) {
            items(all, { it.name }) { l ->
                Column(Modifier.fillMaxWidth().clickable(role = Role.Button) { open = if (open == l.name) "" else l.name }.heightIn(min = 56.dp).padding(horizontal = 18.dp, vertical = 8.dp).animateContentSize()) {
                    Text(l.name, style = MaterialTheme.typography.bodyLarge)
                    Text(l.licence, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (open == l.name) Text(l.text, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }
}
