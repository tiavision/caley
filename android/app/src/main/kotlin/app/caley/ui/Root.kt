package app.caley.ui

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.navigation.NavDestination.Companion.hasRoute
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.toRoute
import app.caley.Caley
import app.caley.Opening
import app.caley.R
import app.caley.SignedIn
import app.caley.Topic
import app.caley.Writing
import app.caley.core.MailRef
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlin.reflect.KClass

private class Tab(val route: Any, val type: KClass<*>, val icon: ImageVector, val label: Int)
private val tabs = listOf(
    Tab(TodayRoute, TodayRoute::class, Icons.Today, R.string.today), Tab(MailRoute, MailRoute::class, Icons.Mail, R.string.mail),
    Tab(CalendarRoute, CalendarRoute::class, Icons.Calendar, R.string.calendar), Tab(TasksRoute, TasksRoute::class, Icons.Tasks, R.string.tasks),
    Tab(WikiRoute, WikiRoute::class, Icons.Wiki, R.string.wiki),
)

@Composable fun Root(caley: Caley) {
    val look by caley.settings.look.collectAsState()
    CaleyTheme(look) {
        CompositionLocalProvider(LocalCaley provides caley) {
            androidx.compose.material3.Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                val signedIn by caley.signedIn.collectAsState()
                if (signedIn == SignedIn.NO) SignInScreen() else Main(caley, signedIn)
            }
        }
    }
}

@Composable private fun Main(caley: Caley, signedIn: SignedIn) {
    val controller = rememberNavController()
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val resources = LocalResources.current
    val nav = remember(controller) { Nav(controller, caley, scope, context) }
    val snacks = remember { SnackbarHostState() }
    LaunchedEffect(Unit) {
        // the newest is the one that can still be undone: it takes the place of the one before
        caley.notices.receiveAsFlow().collectLatest { n ->
            val text = resources.getString(n.text, *n.args.toTypedArray())
            val answer = snacks.showSnackbar(text, n.undo?.let { resources.getString(R.string.undo) }, duration = SnackbarDuration.Short)
            if (answer == SnackbarResult.ActionPerformed && n.undo != null) caley.scope.launch { if (!caley.offline.undo(n.undo)) caley.say(R.string.too_late) }
        }
    }
    LaunchedEffect(nav) {
        for (o in caley.openings) when (o) {
            is Opening.To -> nav.open(o.target)
            is Opening.Write -> nav.write(Writing(o.mail))
        }
    }
    val entry by controller.currentBackStackEntryAsState()
    val here = tabs.firstOrNull { t -> entry?.destination?.hasRoute(t.type) == true }
    CompositionLocalProvider(LocalNotice provides (snacks.currentSnackbarData != null), LocalNav provides nav) {
        Scaffold(
            contentWindowInsets = WindowInsets(0),
            containerColor = MaterialTheme.colorScheme.background,
            bottomBar = { if (here != null) Tabs(here, nav) },
            snackbarHost = { SnackbarHost(snacks, Modifier.imePadding().padding(bottom = if (here == null) 88.dp else 0.dp)) },
        ) { room ->
            NavHost(
                controller, MailRoute, Modifier.fillMaxSize().padding(room),
                enterTransition = { if (isTab(targetState.destination)) fadeIn() else slideInHorizontally { it / 4 } + fadeIn() },
                exitTransition = { if (isTab(targetState.destination)) fadeOut() else ExitTransition.KeepUntilTransitionsFinished },
                popEnterTransition = { if (isTab(initialState.destination)) fadeIn() else EnterTransition.None },
                popExitTransition = { if (isTab(initialState.destination)) fadeOut() else slideOutHorizontally { it / 3 } + fadeOut() },
            ) {
                composable<TodayRoute> { TodayScreen() }
                composable<MailRoute> { MailScreen() }
                composable<CalendarRoute> { CalendarScreen() }
                composable<TasksRoute> { TasksScreen() }
                composable<WikiRoute> { WikiScreen() }
                composable<ReadRoute> { val r = it.toRoute<ReadRoute>(); ReadScreen(MailRef(r.account, r.mailbox, r.uid)) }
                composable<WriteRoute> { WriteScreen(it.toRoute<WriteRoute>().id) }
                composable<PageRoute> { val r = it.toRoute<PageRoute>(); PageScreen(r.space, r.id) }
                composable<EditRoute> { val r = it.toRoute<EditRoute>(); EditScreen(r.space, r.id) }
                composable<PeopleRoute> { PeopleScreen() }
                composable<PersonRoute> { PersonScreen(it.toRoute()) }
                composable<SearchRoute> { SearchScreen() }
                composable<SettingsRoute> { SettingsScreen() }
            }
        }
        nav.over?.let { Overs(it) { nav.over = null } }
        if (signedIn == SignedIn.AGAIN) Box(Modifier.fillMaxSize(), Alignment.Center) { SignInAgain() }
    }
}

private fun isTab(d: androidx.navigation.NavDestination) = tabs.any { d.hasRoute(it.type) }

@Composable private fun Tabs(here: Tab, nav: Nav) {
    val caley = LocalCaley.current
    val unread = load(caley.repo.unread, Topic.MAIL).value
    // the inboxes' new mail: what the Mail screen opens with
    val new = unread?.mailboxes?.values?.sumOf { it["INBOX"] ?: 0 } ?: 0
    NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainer) {
        for (t in tabs) NavigationBarItem(
            selected = t === here, onClick = { if (t !== here) nav.tab(t.route) },
            icon = {
                if (t.route == MailRoute && new > 0) BadgedBox({ Badge { Text(if (new > 99) "99+" else "$new") } }) { Icon(t.icon, null, Modifier.size(22.dp)) }
                else Icon(t.icon, null, Modifier.size(22.dp))
            },
            label = { Text(stringResource(t.label), maxLines = 1) },
        )
    }
}
