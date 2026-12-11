package com.nickalie.ngteams.ui

import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.MicrosoftSignInEnd
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.NewAdminForm
import com.nickalie.ngteams.core.ffi.OwnServerForm
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.ui.accounts.AccountSet
import com.nickalie.ngteams.ui.accounts.RunEnd
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.signin.SignIns
import kotlinx.coroutines.CompletableDeferred

const val SERVER = "https://chat.example.test"

/** A made-up account of the own server [SERVER]. */
fun account(
    upn: String,
    name: String?,
) = AccountInfo(
    id = "$SERVER/$upn",
    upn = upn,
    name = name,
    server = SERVER,
    signedIn = true,
    running = false,
)

/** Chooses "Own server" on the sign-in form, if the form shows the choice. */
fun ComposeTestRule.ownServer() {
    if (onAllNodesWithTag("sign-in-kind-own").fetchSemanticsNodes().isNotEmpty()) {
        onNodeWithTag("sign-in-kind-own").performClick()
        waitForIdle()
    }
}

/**
 * The sign-in steps of a test: each call is recorded and answered from [ends] (own server) or [microsoftEnds] in
 * order; a sign-in answers only after [held] completes, if a test set it.
 */
class FakeSignIns(
    vararg ends: OwnSignInEnd,
) : SignIns {
    val ends = ArrayDeque(ends.toList())
    val microsoftEnds = ArrayDeque<MicrosoftSignInEnd>()
    val calls = mutableListOf<String>()
    var needsAdmin: Boolean? = null
    var held: CompletableDeferred<Unit>? = null

    private fun next(call: String): OwnSignInEnd {
        calls += call
        return ends.removeFirstOrNull() ?: throw MobileException.Stopped()
    }

    override suspend fun microsoft(upn: String): MicrosoftSignInEnd {
        val call = "microsoft $upn"
        held?.let {
            calls += "held $call"
            it.await()
        }
        calls += call
        return microsoftEnds.removeFirstOrNull() ?: throw MobileException.Stopped()
    }

    /** What [allowHost] throws, if a test set it. */
    var allowHostFails: MobileException? = null

    override suspend fun allowHost(
        upn: String,
        host: String,
    ) {
        calls += "allowHost $upn $host"
        allowHostFails?.let { throw it }
    }

    override suspend fun needsAdmin(server: OwnServerForm): Boolean? {
        calls += "needsAdmin ${server.address} ${server.caFile}"
        return needsAdmin
    }

    override suspend fun signIn(
        again: String?,
        server: OwnServerForm,
        user: String,
        password: String,
    ): OwnSignInEnd {
        val call = "signIn $again ${server.address} ${server.caFile} $user $password"
        held?.let {
            calls += "held $call"
            it.await()
        }
        return next(call)
    }

    override suspend fun createAdmin(
        server: OwnServerForm,
        admin: NewAdminForm,
    ) = next("createAdmin ${server.address} ${admin.code} ${admin.user} ${admin.displayName} ${admin.password}")

    override suspend fun changePassword(
        again: String?,
        server: OwnServerForm,
        user: String,
        current: String,
        new: String,
    ) = next("changePassword $again ${server.address} $user $current $new")
}

/** The account set of a test: [accounts] in order; each run ends when the test ends it. */
class FakeAccountSet(
    vararg accounts: AccountInfo,
) : AccountSet {
    val accounts = accounts.toMutableList()
    val calls = mutableListOf<String>()
    private val runs = mutableMapOf<String, CompletableDeferred<RunEnd>>()
    var refuse = false

    /** Ends the run of [id] with [end]. */
    fun end(
        id: String,
        end: RunEnd,
    ) {
        runs[id]?.complete(end)
    }

    override suspend fun accounts(): List<AccountInfo> = accounts.toList()

    /** The chats that each run shows, by account. */
    val live = mutableMapOf<String, LiveAccount>()

    override suspend fun run(
        id: String,
        live: (LiveAccount) -> Unit,
    ): RunEnd {
        calls += "run $id"
        val end = CompletableDeferred<RunEnd>()
        runs[id] = end
        this.live[id]?.let(live)
        return end.await()
    }

    override suspend fun signOut(id: String) {
        calls += "signOut $id"
        if (refuse) throw MobileException.Failed("secrets")
        end(id, RunEnd.Stopped)
    }

    override suspend fun remove(id: String) {
        calls += "remove $id"
        if (refuse) throw MobileException.Failed("files")
        accounts.removeAll { it.id == id }
        end(id, RunEnd.Stopped)
    }
}
