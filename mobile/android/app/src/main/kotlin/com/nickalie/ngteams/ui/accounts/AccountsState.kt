package com.nickalie.ngteams.ui.accounts

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.MobileException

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

    /** Starts the account [id] and pulls its changes until it ends. */
    suspend fun run(id: String): RunEnd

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

/**
 * The accounts as the app shows them (the desktop's `teams_ui::accounts`): the list of the facade, the one shown,
 * which are signed out, and the sign-in that is open. Each sign-in of an account gives it a new run.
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

    private val ends = mutableStateMapOf<String, RunEnd>()
    private val runs = mutableStateMapOf<String, Int>()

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
        if (loaded.none { it.id == shown }) shown = loaded.firstOrNull()?.id
    }

    /** Runs [id] until it ends: the app calls it one time for each run. */
    suspend fun runAccount(id: String) {
        ends.remove(id)
        val end = set.run(id)
        // a sign-out stops the run and says itself how it ended
        if (id !in ends) ends[id] = end
    }

    fun show(id: String) {
        shown = id
    }

    fun ask(ask: Ask) {
        asking = ask
        problem = false
    }

    fun cancel() {
        asking = null
    }

    /** [account] signed in: it shows, and a new run of it starts. */
    suspend fun signed(account: AccountInfo) {
        asking = null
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
}
