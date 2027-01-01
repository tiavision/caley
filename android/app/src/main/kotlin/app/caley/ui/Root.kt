package app.caley.ui

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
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
import androidx.lifecycle.compose.LifecycleStartEffect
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
            val answer = snacks.showSnackbar(text, n.undo?.let { resources.getString(R.string.undo) }, duration = if (n.long) SnackbarDuration.Long else SnackbarDuration.Short)
            if (answer == SnackbarResult.ActionPerformed && n.undo != null) caley.scope.launch { n.undo() }
        }
    }
    LaunchedEffect(nav) {
        for (o in caley.openings) when (o) {
            is Opening.To -> nav.open(o.target)
            is Opening.Write -> nav.write(o)
            is Opening.File -> nav.file(o.kind, o.bytes, shared = o.mail)
            is Opening.Go -> nav.go(o.to)
            is Opening.Again -> nav.write(o.writing)
        }
    }
    // the first mail opens as fast as the ones after it
    val dark = LocalDark.current
    LifecycleStartEffect(dark) { caley.mailPages.prepare(dark); onStopOrDispose { caley.mailPages.drop() } }
    val entry by controller.currentBackStackEntryAsState()
    val here = tabs.firstOrNull { t -> entry?.destination?.hasRoute(t.type) == true }
    CompositionLocalProvider(LocalNotice provides (snacks.currentSnackbarData != null), LocalNav provides nav) {
        Scaffold(
            contentWindowInsets = WindowInsets(0),
            containerColor = MaterialTheme.colorScheme.background,
            // (above the tabs, or what a screen without them has at the bottom)
            snackbarHost = { SnackbarHost(snacks, Modifier.imePadding().navigationBarsPadding().padding(bottom = if (here == null) 88.dp else 80.dp)) },
        ) { room ->
            NavHost(
                controller, MailRoute, Modifier.fillMaxSize().padding(room),
                // each screen has a ground of its own (Ground): one comes over the other, or goes and leaves it as it was.
                // Between tabs only the new one fades in, so the bar they both have does not blink
                enterTransition = { if (isTab(targetState.destination)) fadeIn(tween(120)) else slideInHorizontally { it } },
                exitTransition = { ExitTransition.KeepUntilTransitionsFinished },
                popEnterTransition = { EnterTransition.None },
                popExitTransition = { if (isTab(initialState.destination)) fadeOut(tween(120)) else slideOutHorizontally { it } },
                // the system's back, its gesture and its button alike, has transitions of its own (by default the screen
                // shrinks while the one before fades in): the same way out, under the finger
                predictivePopEnterTransition = { EnterTransition.None },
                predictivePopExitTransition = { if (isTab(initialState.destination)) fadeOut(tween(120)) else slideOutHorizontally(tween(250, easing = LinearEasing)) { it } },
            ) {
                composable<TodayRoute> { WithTabs(TodayRoute, nav) { TodayScreen() } }
                composable<MailRoute> { WithTabs(MailRoute, nav) { MailScreen() } }
                composable<CalendarRoute> { WithTabs(CalendarRoute, nav) { CalendarScreen() } }
                composable<TasksRoute> { WithTabs(TasksRoute, nav) { TasksScreen() } }
                composable<WikiRoute> { WithTabs(WikiRoute, nav) { WikiScreen() } }
                composable<ReadRoute> { val r = it.toRoute<ReadRoute>(); Ground { ReadScreen(MailRef(r.account, r.mailbox, r.uid)) } }
                composable<WriteRoute> { e -> Ground { WriteScreen(e.toRoute<WriteRoute>().id) } }
                composable<PageRoute> { val r = it.toRoute<PageRoute>(); Ground { PageScreen(r.space, r.id) } }
                composable<EditRoute> { val r = it.toRoute<EditRoute>(); Ground { EditScreen(r.space, r.id) } }
                composable<EventRoute> { Ground { EventScreen() } }
                composable<TaskRoute> { Ground { TaskScreen() } }
                composable<ContactRoute> { Ground { ContactScreen() } }
                composable<PeopleRoute> { Ground { PeopleScreen() } }
                composable<PersonRoute> { e -> Ground { PersonScreen(e.toRoute()) } }
                composable<SearchRoute> { Ground { SearchScreen() } }
                composable<HistoryRoute> { val r = it.toRoute<HistoryRoute>(); Ground { HistoryScreen(r.space, r.id, r.title) } }
                composable<TrashRoute> { val r = it.toRoute<TrashRoute>(); Ground { TrashScreen(r.space) } }
                composable<MailSearchRoute> { val r = it.toRoute<MailSearchRoute>(); Ground { MailSearchScreen(r) } }
                composable<SealedSearchRoute> { val r = it.toRoute<SealedSearchRoute>(); Ground { SealedSearchScreen(r.space, r.q) } }
                composable<SettingsRoute> { Ground { SettingsScreen() } }
                composable<EncryptionRoute> { Ground { EncryptionScreen() } }
                composable<LicencesRoute> { Ground { LicencesScreen() } }
            }
        }
        nav.over?.let { Overs(it) { nav.over = null } }
        HomeAccess()
        if (signedIn == SignedIn.AGAIN) Box(Modifier.fillMaxSize(), Alignment.Center) { SignInAgain() }
    }
}

/** A screen covers the one it comes over. */
@Composable private fun Ground(content: @Composable () -> Unit) = Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) { content() }

// (the bar belongs to the tabs' screens, not to the frame around all: it does not come or go under a moving screen)
@Composable private fun WithTabs(route: Any, nav: Nav, content: @Composable () -> Unit) = Ground {
    Column { Box(Modifier.weight(1f)) { content() }; Problems(); Tabs(tabs.first { it.route == route }, nav) }
}

internal fun isTab(d: androidx.navigation.NavDestination) = tabs.any { d.hasRoute(it.type) }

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
