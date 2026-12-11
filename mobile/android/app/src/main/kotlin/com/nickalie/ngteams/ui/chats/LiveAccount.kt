package com.nickalie.ngteams.ui.chats

import android.content.Context
import android.text.format.DateFormat
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.nickalie.ngteams.core.ffi.Change
import com.nickalie.ngteams.core.ffi.ChatList
import com.nickalie.ngteams.core.ffi.ChatViewInterface
import com.nickalie.ngteams.core.ffi.ClockRecord
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.PersonChoice
import com.nickalie.ngteams.core.ffi.Picture
import com.nickalie.ngteams.core.ffi.TeamList
import java.util.TimeZone

/** What the chat screens read of a running account: the facade's session, or a fake in a test. */
interface ChatSource {
    suspend fun chats(clock: ClockRecord): ChatList

    /** Catches the account up with its chat service now. */
    suspend fun sync()

    fun open(id: String): ChatViewInterface

    suspend fun picture(src: String): Picture?

    /** The teams list. */
    suspend fun teams(): TeamList

    /** The team's channel [id]: its posts. */
    fun openChannel(id: String): ChatViewInterface

    /** The thread of the post [post] in the channel [channel]. */
    fun openThread(
        channel: String,
        post: String,
    ): ChatViewInterface

    /** The picture of the team [team], when it has one. */
    suspend fun teamPicture(team: String): Picture?

    /** Who New message's "To:" line offers for [query]. */
    suspend fun findPeople(
        query: String,
        clock: ClockRecord,
    ): List<PersonChoice>

    /** Sends [draft] as the first message to [people]; the chat it went to. */
    suspend fun startChat(
        people: List<String>,
        topic: String?,
        draft: Draft,
        clock: ClockRecord,
    ): String
}

/** How long a typing signal holds without another one, as on the desktop (`teams_ui::models::TYPING_TIMEOUT`). */
const val TYPING_TIMEOUT_MS = 25_000L

/**
 * A running account as the screens see it: its [source], a [revision] that grows with each change of its chats (the
 * screens read their state again then), the unread total of its list for the rail, and who types where.
 */
@Stable
class LiveAccount(
    val source: ChatSource,
    private val now: () -> Long = System::currentTimeMillis,
) {
    var revision by mutableIntStateOf(0)
        private set

    /** The pictures of its messages, decoded. */
    val pictures = Pictures(source)

    /** The pictures of its teams, by team, decoded. */
    val teamPictures = Pictures(source::teamPicture)

    /** The listed chats with anything unread, as the last load of the list counted them. */
    var unreadChats by mutableLongStateOf(0L)

    /** The last catch-up failed: the chat service did not answer. A catch-up that goes through clears it. */
    var catchUpFailed by mutableStateOf(false)
        private set

    /** Catches the account up now: without a push channel, the engine catches up only when asked. */
    suspend fun catchUp() {
        catchUpFailed =
            try {
                source.sync()
                false
            } catch (_: MobileException) {
                true
            }
    }

    /** By chat: who types there (MRIs), until when. */
    private val typing = mutableStateMapOf<String, Map<String, Long>>()

    /** Takes a batch of changes of the account. */
    fun changed(changes: List<Change>) {
        var chats = false
        for (change in changes) {
            when (change) {
                is Change.Typing -> {
                    typed(change)
                }

                is Change.Messages -> {
                    // a message from someone ends their typing; the change does not say whose it is
                    typing.remove(change.conversation)
                    chats = true
                }

                is Change.CatchUpFailed -> {
                    catchUpFailed = true
                }

                is Change.Conversations -> {
                    catchUpFailed = false
                    chats = true
                }

                is Change.Conversation,
                is Change.Teams,
                is Change.Person,
                is Change.Presence,
                -> {
                    chats = true
                }

                is Change.Connection, is Change.SignedOut -> {}
            }
        }
        if (chats) revision += 1
    }

    /** The people who type in [conversation] now. */
    fun typing(conversation: String): List<String> {
        val at = now()
        return typing[conversation]
            .orEmpty()
            .filterValues { it > at }
            .keys
            .sorted()
    }

    /** Whether anyone types anywhere: the screens look again when a signal ends. */
    fun anyTyping(): Boolean = typing.isNotEmpty()

    /** Forgets the signals that ended. */
    fun expire() {
        val at = now()
        for ((conversation, who) in typing.toMap()) {
            val left = who.filterValues { it > at }
            if (left.isEmpty()) {
                typing.remove(conversation)
            } else if (left != who) {
                typing[conversation] = left
            }
        }
    }

    private fun typed(change: Change.Typing) {
        val who = change.who ?: return
        val current = typing[change.conversation].orEmpty()
        val next = if (change.on) current + (who to now() + TYPING_TIMEOUT_MS) else current - who
        if (next.isEmpty()) typing.remove(change.conversation) else typing[change.conversation] = next
    }
}

/** The clock of the device now: its zone (and its offset from UTC now) and its 12- or 24-hour setting. */
fun deviceClock(
    context: Context,
    now: Long = System.currentTimeMillis(),
): ClockRecord =
    ClockRecord(
        nowMs = now,
        zone = TimeZone.getDefault().id,
        utcOffsetMinutes = TimeZone.getDefault().getOffset(now) / 60_000,
        twelveHour = !DateFormat.is24HourFormat(context),
    )
