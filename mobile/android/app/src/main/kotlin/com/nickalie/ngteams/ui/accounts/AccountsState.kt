package com.nickalie.ngteams.ui.accounts

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.setValue
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.ui.chats.LiveAccount

/** How the run of an account ended. */
sealed interface RunEnd {
    /** It has no tokens, or its session signed out: it must sign in again. */
    data object SignedOut : RunEnd

    /** Its engine stopped: a sign-out, a removal or a new sign-in stopped it. */
    data object Stopped : RunEnd

    /** Its engine did not start, for [reason]. */
    data class Failed(
        val reason: String,
    ) : RunEnd
}

/** The account set of the facade, as the account screens use it. */
interface AccountSet {
    suspend fun accounts(): List<AccountInfo>

    /** Starts the account [id], gives its screens' state to [live], and pulls its changes until it ends. */
    suspend fun run(
        id: String,
        live: (LiveAccount) -> Unit,
    ): RunEnd

    suspend fun signOut(id: String)

    suspend fun remove(id: String)
}

/** What the sign-in screen asks for. */
sealed interface Ask {
    /** Another account. */
    data object New : Ask

    /** The account [account] again. */
    data class Again(
        val account: AccountInfo,
    ) : Ask
}

private const val ASK_NEW = "new"

/** What the pane of the shown account lists, as the tabs of the phone's Teams. */
enum class PaneTab { CHAT, TEAMS }

/** Where the saver keeps the open chat. */
private const val OPEN_CHAT = 3

/** Where the saver keeps the pane's tab. */
private const val TAB = 4
private const val ASK_AGAIN = "again:"

/**
 * The accounts as the app shows them (the desktop's `teams_ui::accounts`): the list of the facade, the one shown,
 * which are signed out, and the sign-in that is open. Each sign-in of an account gives it a new run. A new activity
 * gets the shown account and the open sign-in through [saver].
 */
@Stable
class AccountsState(
    private val set: AccountSet,
) {
    /** Null until the facade answers. */
    var accounts: List<AccountInfo>? by mutableStateOf(null)
        private set
    var shown: String? by mutableStateOf(null)
        private set
    var asking: Ask? by mutableStateOf(null)
        private set

    /** A line that says that the last sign-out or removal did not go through. */
    var problem by mutableStateOf(false)
        private set

    /** The number of the sign-in that shows: each new sign-in form gets a new number, so it starts empty. */
    var asked by mutableIntStateOf(0)
        private set

    /** The account of a restored [Ask.Again], until the list of the facade gives it. */
    private var againId: String? = null

    private val ends = mutableStateMapOf<String, RunEnd>()
    private val runs = mutableStateMapOf<String, Int>()
    private val running = mutableStateMapOf<String, LiveAccount>()

    /** The chats of each account while it runs. */
    val live: Map<String, LiveAccount> get() = running

    /** The chat of the shown account that shows over the accounts, if one does: a row opens it, "Back" closes it. */
    var openChat: String? by mutableStateOf(null)

    /** What the pane of the shown account lists: its chats or its teams. */
    var tab: PaneTab by mutableStateOf(PaneTab.CHAT)

    /** The sign-in shows: there is no account, or one was asked. */
    val signingIn: Boolean get() = accounts?.isEmpty() == true || asking != null

    /** The number of the run of [id]: it changes after each sign-in, so the run starts again. */
    fun run(id: String): Int = runs[id] ?: 0

    /** How the last run of [id] ended; null while it runs. */
    fun end(id: String): RunEnd? = ends[id]

    /** Reads the accounts again; the shown one stays if it is there, else the first shows. */
    suspend fun load() {
        val loaded =
            try {
                set.accounts()
            } catch (_: MobileException) {
                emptyList()
            }
        accounts = loaded
        againId?.let { id ->
            againId = null
            asking = loaded.firstOrNull { it.id == id }?.let(Ask::Again)
        }
        if (loaded.none { it.id == shown }) shown = loaded.firstOrNull()?.id
    }

    /** Runs [id] until it ends: the app calls it one time for each run. */
    suspend fun runAccount(id: String) {
        ends.remove(id)
        val end =
            try {
                set.run(id) { started -> running[id] = started }
            } finally {
                running.remove(id)
            }
        // a sign-out stops the run and says itself how it ended
        if (id !in ends) ends[id] = end
    }

    fun show(id: String) {
        if (shown != id) openChat = null
        shown = id
    }

    fun ask(ask: Ask) {
        asking = ask
        asked += 1
        problem = false
    }

    fun cancel() {
        asking = null
        asked += 1
    }

    /** [account] signed in: it shows, and a new run of it starts. */
    suspend fun signed(account: AccountInfo) {
        asking = null
        asked += 1
        ends.remove(account.id)
        runs[account.id] = run(account.id) + 1
        load()
        shown = account.id
    }

    /** "Sign out": the account stays, signed out. */
    suspend fun signOut(id: String) {
        problem =
            try {
                set.signOut(id)
                ends[id] = RunEnd.SignedOut
                false
            } catch (_: MobileException) {
                true
            }
    }

    /** "Sign out and remove": the account goes; after the last one, the sign-in shows. */
    suspend fun remove(id: String) {
        problem =
            try {
                set.remove(id)
                ends.remove(id)
                false
            } catch (_: MobileException) {
                true
            }
        load()
    }

    companion object {
        /** Keeps the shown account, the sign-in asked for and its number; the list and the runs come again. */
        fun saver(set: AccountSet): Saver<AccountsState, Any> =
            listSaver(
                save = { state ->
                    val ask =
                        when (val asking = state.asking) {
                            null -> null
                            Ask.New -> ASK_NEW
                            is Ask.Again -> ASK_AGAIN + asking.account.id
                        }
                    listOf(state.shown, ask, state.asked, state.openChat, state.tab.name)
                },
                restore = { saved ->
                    AccountsState(set).apply {
                        shown = saved[0] as String?
                        val ask = saved[1] as String?
                        if (ask == ASK_NEW) asking = Ask.New
                        againId = ask?.removePrefix(ASK_AGAIN)?.takeIf { ask.startsWith(ASK_AGAIN) }
                        asked = saved[2] as Int
                        openChat = saved[OPEN_CHAT] as String?
                        tab = PaneTab.entries.firstOrNull { it.name == saved.getOrNull(TAB) } ?: PaneTab.CHAT
                    }
                },
            )
    }
}
