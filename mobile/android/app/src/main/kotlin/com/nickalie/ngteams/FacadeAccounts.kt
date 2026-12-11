package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.AccountSessionInterface
import com.nickalie.ngteams.core.ffi.Change
import com.nickalie.ngteams.core.ffi.ClockRecord
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.MicrosoftSignInEnd
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.MobileInterface
import com.nickalie.ngteams.core.ffi.NewAdminForm
import com.nickalie.ngteams.core.ffi.OwnServerForm
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.ui.accounts.AccountSet
import com.nickalie.ngteams.ui.accounts.RunEnd
import com.nickalie.ngteams.ui.chats.ChatSource
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.signin.ActivityPages
import com.nickalie.ngteams.ui.signin.OpenPage
import com.nickalie.ngteams.ui.signin.SignIns
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

/** The changes that one pull takes at most. */
private const val PULL: UInt = 64u

/** The chats of a running account of the facade. */
private class SessionChats(
    private val session: AccountSessionInterface,
) : ChatSource {
    override suspend fun chats(clock: ClockRecord) = session.chats(clock)

    override suspend fun sync() = session.sync()

    override fun open(id: String) = session.openChat(id)

    override suspend fun picture(src: String) = session.picture(src)

    override suspend fun teams() = session.teams()

    override fun openChannel(id: String) = session.openChannel(id)

    override fun openThread(
        channel: String,
        post: String,
    ) = session.openThread(channel, post)

    override suspend fun teamPicture(team: String) = session.teamPicture(team)

    override suspend fun findPeople(
        query: String,
        clock: ClockRecord,
    ) = session.findPeople(query, clock)

    override suspend fun startChat(
        people: List<String>,
        topic: String?,
        draft: Draft,
        clock: ClockRecord,
    ) = session.startChat(people, topic, draft, clock)
}

/** The account set and the sign-ins of the facade [mobile]; [pages] shows the page of a Microsoft sign-in. */
class FacadeAccounts(
    private val mobile: MobileInterface,
    private val pages: ActivityPages,
) : AccountSet,
    SignIns {
    override suspend fun accounts(): List<AccountInfo> = mobile.accounts()

    override suspend fun run(
        id: String,
        live: (LiveAccount) -> Unit,
    ): RunEnd {
        val session =
            try {
                mobile.account(id)
            } catch (error: MobileException) {
                return when (error) {
                    is MobileException.SignedOut -> RunEnd.SignedOut
                    is MobileException.Stopped -> RunEnd.Stopped
                    else -> RunEnd.Failed(error.message.orEmpty())
                }
            }
        val running = LiveAccount(SessionChats(session))
        live(running)
        return coroutineScope {
            // the first catch-up: a push channel that does not connect never starts one
            val first = launch { running.catchUp() }
            pull(session, running).also { first.cancel() }
        }
    }

    /** Pulls the changes of [session] into [running] until it ends. */
    private suspend fun pull(
        session: AccountSessionInterface,
        running: LiveAccount,
    ): RunEnd {
        while (true) {
            val changes =
                try {
                    session.nextEvents(PULL)
                } catch (_: MobileException) {
                    return RunEnd.Stopped
                }
            if (Change.SignedOut in changes) return RunEnd.SignedOut
            running.changed(changes)
        }
    }

    override suspend fun signOut(id: String) = mobile.signOut(id)

    override suspend fun remove(id: String) = mobile.remove(id)

    override suspend fun microsoft(upn: String): MicrosoftSignInEnd {
        val signIn = mobile.microsoftSignIn(upn)
        signIn.page()?.let { page -> pages.show(OpenPage(signIn, page)) }
        return signIn.finish()
    }

    override suspend fun allowHost(
        upn: String,
        host: String,
    ) = mobile.addIdpHost(upn, host)

    override suspend fun needsAdmin(server: OwnServerForm): Boolean? = mobile.ownNeedsAdmin(server)

    override suspend fun signIn(
        again: String?,
        server: OwnServerForm,
        user: String,
        password: String,
    ): OwnSignInEnd = mobile.ownSignIn(again, server, user, password)

    override suspend fun createAdmin(
        server: OwnServerForm,
        admin: NewAdminForm,
    ): OwnSignInEnd = mobile.ownCreateAdmin(server, admin)

    override suspend fun changePassword(
        again: String?,
        server: OwnServerForm,
        user: String,
        current: String,
        new: String,
    ): OwnSignInEnd = mobile.ownChangePassword(again, server, user, current, new)
}
