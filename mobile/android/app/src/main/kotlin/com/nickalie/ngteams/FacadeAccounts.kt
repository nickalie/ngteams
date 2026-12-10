package com.nickalie.ngteams

import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.AccountSessionInterface
import com.nickalie.ngteams.core.ffi.Change
import com.nickalie.ngteams.core.ffi.ClockRecord
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.MobileInterface
import com.nickalie.ngteams.core.ffi.NewAdminForm
import com.nickalie.ngteams.core.ffi.OwnServerForm
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.ui.accounts.AccountSet
import com.nickalie.ngteams.ui.accounts.RunEnd
import com.nickalie.ngteams.ui.chats.ChatSource
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.signin.SignIns

/** The changes that one pull takes at most. */
private const val PULL: UInt = 64u

/** The chats of a running account of the facade. */
private class SessionChats(
    private val session: AccountSessionInterface,
) : ChatSource {
    override suspend fun chats(clock: ClockRecord) = session.chats(clock)

    override fun open(id: String) = session.openChat(id)

    override suspend fun picture(src: String) = session.picture(src)

    override suspend fun findPeople(
        query: String,
        clock: ClockRecord,
    ) = session.findPeople(query, clock)

    override suspend fun chatWith(
        people: List<String>,
        topic: String?,
        clock: ClockRecord,
    ) = session.chatWith(people, topic, clock)

    override suspend fun startChat(
        people: List<String>,
        topic: String?,
        draft: Draft,
        clock: ClockRecord,
    ) = session.startChat(people, topic, draft, clock)
}

/** The account set and the own-server sign-in of the facade [mobile]. */
class FacadeAccounts(
    private val mobile: MobileInterface,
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
        return pull(session, running)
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
