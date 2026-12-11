package com.nickalie.ngteams

import android.content.Context
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.createSavedStateHandle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.Config
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.FirstRunStatus
import com.nickalie.ngteams.core.ffi.Mobile
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.ThemeRecord
import com.nickalie.ngteams.ui.accounts.AccountActions
import com.nickalie.ngteams.ui.accounts.AccountSet
import com.nickalie.ngteams.ui.accounts.AccountsScreen
import com.nickalie.ngteams.ui.accounts.AccountsState
import com.nickalie.ngteams.ui.accounts.Ask
import com.nickalie.ngteams.ui.accounts.RunEnd
import com.nickalie.ngteams.ui.chats.ChatScreen
import com.nickalie.ngteams.ui.chats.CountUnread
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.NEW_CHAT
import com.nickalie.ngteams.ui.chats.NewChatScreen
import com.nickalie.ngteams.ui.chats.Target
import com.nickalie.ngteams.ui.chats.backFrom
import com.nickalie.ngteams.ui.chats.threadTarget
import com.nickalie.ngteams.ui.compose.ComposerState
import com.nickalie.ngteams.ui.compose.KeptDrafts
import com.nickalie.ngteams.ui.signin.ActivityPages
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.signin.CaFiles
import com.nickalie.ngteams.ui.signin.KeptSignIn
import com.nickalie.ngteams.ui.signin.SignInScreen
import com.nickalie.ngteams.ui.signin.SignIns
import com.nickalie.ngteams.ui.start.StartScreen
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import com.nickalie.ngteams.ui.theme.defaultTheme
import com.nickalie.ngteams.update.AppUpdate
import com.nickalie.ngteams.update.UpdatePrompt
import com.nickalie.ngteams.update.appUpdate
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.io.File

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val mobile = startFacade(this)
        // next to the accounts file of the facade (files/config)
        val caFiles = CaFiles(File(filesDir, "config/certificates"), contentResolver)
        val update = appUpdate(this)
        update?.check()
        setContent { App(mobile, caFiles::keep, update) }
    }
}

/** The facade of the process: the first call makes it over the files of the app and the Keystore sealer. */
fun startFacade(context: Context): Mobile {
    val files = context.filesDir
    return Mobile.start(
        Config(
            filesDir = files.absolutePath,
            logDir = File(files, "logs").absolutePath,
            platform = keystorePlatform(context),
        ),
    )
}

/**
 * The app over [mobile]: the saved theme, or the default one of the system mode until the facade answers. The first
 * run shows until it is confirmed, then the sign-in or the accounts. [keepCa] keeps a certificate authority file that
 * the user picked. [update] is the self-update of the `github` build, if it is on.
 */
@Composable
fun App(
    mobile: Mobile,
    keepCa: suspend (Uri) -> CaChoice,
    update: AppUpdate? = null,
) {
    val context = LocalContext.current.applicationContext
    val windows = remember(context) { ActivityPages(context) }
    val accounts = remember(mobile, windows) { FacadeAccounts(mobile, windows) }
    FacadeTheme(mobile::activeTheme) {
        Start(mobile::firstRun, mobile::chooseFirstRun, mobile::confirmFirstRun) { held ->
            Accounts(accounts, accounts, keepCa, held = held)
        }
        update?.let { UpdatePrompt(it) }
    }
}

/**
 * The first run over the facade: [firstRun] reads it, [choose] saves each change of a switch (so a new activity shows
 * the switches as the user left them), [confirm] saves the choices and the confirmation. The calls go one after the
 * other, in the order of the clicks. A change or a confirmation that the facade refuses keeps the screen, with a line
 * that says so. After the confirmation, [content] shows; its `held` says that the choices hold only until the app
 * closes.
 */
@Composable
fun Start(
    firstRun: suspend () -> FirstRunStatus,
    choose: suspend (FirstRunChoices) -> Unit,
    confirm: suspend (FirstRunChoices) -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable (held: Boolean) -> Unit,
) {
    var status: FirstRunStatus? by remember { mutableStateOf(null) }
    var unsaved by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val inOrder = remember { Mutex() }
    LaunchedEffect(firstRun) { status = firstRun() }

    fun save(
        choices: FirstRunChoices,
        call: suspend (FirstRunChoices) -> Unit,
        saved: () -> Unit = {},
    ) {
        scope.launch {
            inOrder.withLock {
                unsaved =
                    try {
                        call(choices)
                        saved()
                        false
                    } catch (_: MobileException) {
                        true
                    }
            }
        }
    }
    val shown = status
    if (shown != null && shown.confirmed) {
        content(shown.held)
    } else {
        StartScreen(
            status = shown,
            onChoose = { choices -> save(choices, choose) },
            onConfirm = { choices ->
                save(choices, confirm) { status = status?.copy(confirmed = true, choices = choices) }
            },
            modifier = modifier,
            unsaved = unsaved,
        )
    }
}

/**
 * The chat, channel or thread [open] of the shown account ([com.nickalie.ngteams.ui.chats.Target]), or New message in
 * its place; [onOpen] opens another one, or none. "Back" from a thread shows its channel again.
 */
@Composable
private fun OpenChat(
    open: String,
    live: LiveAccount,
    composer: ComposerState,
    onOpen: (String?) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (open == NEW_CHAT) {
        NewChatScreen(live = live, onBack = { onOpen(null) }, onStart = onOpen, modifier = modifier)
    } else {
        val channel = Target.of(open) as? Target.Channel
        ChatScreen(
            live = live,
            chat = open,
            onBack = { onOpen(backFrom(open)) },
            modifier = modifier,
            composer = composer,
            onOpenThread = { post -> channel?.let { onOpen(threadTarget(it.id, post)) } },
        )
    }
}

/**
 * The accounts of [set]: the sign-in while there is none or one is asked for, else the rail and the shown account.
 * Each account runs while it shows in the list. [held] says on the first sign-in that the settings file could not be
 * read. A new activity (a rotation, for example) shows the same account or the same sign-in form, with its values:
 * [kept] keeps the form, and [drafts] the box of each chat.
 */
@Composable
fun Accounts(
    set: AccountSet,
    signIns: SignIns,
    keepCa: suspend (Uri) -> CaChoice,
    modifier: Modifier = Modifier,
    held: Boolean = false,
    kept: KeptSignIn = viewModel { KeptSignIn(createSavedStateHandle()) },
    drafts: KeptDrafts = viewModel { KeptDrafts() },
) {
    val state = rememberSaveable(set, saver = AccountsState.saver(set)) { AccountsState(set) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(state, state.asked) { state.load() }
    LaunchedEffect(state, kept.signedIn) {
        kept.signedIn?.let { account ->
            state.signed(account)
            kept.taken()
        }
    }
    val accounts = state.accounts ?: return
    Runs(state, accounts, drafts)
    val shown = accounts.firstOrNull { it.id == state.shown }
    val open = state.openChat
    val live = shown?.let { state.live[it.id] }
    if (!state.signingIn && open != null && live != null) {
        OpenChat(open, live, drafts.box(shown.id, open), onOpen = { id -> state.openChat = id }, modifier = modifier)
    } else if (state.signingIn || shown == null) {
        val again = (state.asking as? Ask.Again)?.account
        val signIn = remember(state.asked, again) { kept.form(state.asked, again) }
        SignInScreen(
            state = signIn,
            signIns = signIns,
            keepCa = keepCa,
            onSignIn = kept::signed,
            modifier = modifier,
            onCancel =
                if (accounts.isEmpty()) {
                    null
                } else {
                    {
                        kept.drop()
                        state.cancel()
                    }
                },
            held = held && accounts.isEmpty(),
            // the sign-in ends also when a new activity replaces this one
            scope = kept.viewModelScope,
        )
    } else {
        ShownAccounts(state, accounts, shown, modifier)
    }
}

/** The accounts' rail and the shown account [shown], which runs. */
@Composable
private fun ShownAccounts(
    state: AccountsState,
    accounts: List<AccountInfo>,
    shown: AccountInfo,
    modifier: Modifier = Modifier,
) {
    val scope = rememberCoroutineScope()
    AccountsScreen(
        accounts = accounts,
        shown = shown,
        end = state.end(shown.id),
        signedOut = { id -> state.end(id) == RunEnd.SignedOut },
        actions =
            AccountActions(
                onShow = state::show,
                onAdd = { state.ask(Ask.New) },
                onSignInAgain = { account -> state.ask(Ask.Again(account)) },
                onSignOut = { id -> scope.launch { state.signOut(id) } },
                onRemove = { id -> scope.launch { state.remove(id) } },
                onOpenChat = { id -> state.openChat = id },
            ),
        modifier = modifier,
        problem = state.problem,
        live = { id -> state.live[id] },
        tab = state.tab,
        onTab = { tab -> state.tab = tab },
    )
}

/**
 * Runs each account of [accounts] while it is in the list, a new run after each sign-in, and counts the unread chats of
 * each running account that does not show (the shown account's list counts its own). An account that leaves the list
 * takes its kept drafts with it.
 */
@Composable
private fun Runs(
    state: AccountsState,
    accounts: List<AccountInfo>,
    drafts: KeptDrafts,
) {
    LaunchedEffect(accounts) { drafts.keepOnly(accounts.map { it.id }) }
    for (account in accounts) {
        key(account.id, state.run(account.id)) {
            LaunchedEffect(Unit) { state.runAccount(account.id) }
        }
        val running = state.live[account.id]
        if (running != null && account.id != state.shown) key(account.id) { CountUnread(running) }
    }
}

/** [content] in the theme that [activeTheme] gives for the system mode, and in the default one until it answers. */
@Composable
fun FacadeTheme(
    activeTheme: suspend (systemDark: Boolean) -> ThemeRecord,
    content: @Composable () -> Unit,
) {
    val systemDark = isSystemInDarkTheme()
    var theme: ThemeRecord by remember(systemDark) { mutableStateOf(defaultTheme(systemDark)) }
    LaunchedEffect(activeTheme, systemDark) { theme = activeTheme(systemDark) }
    NgTeamsTheme(theme, content)
}
