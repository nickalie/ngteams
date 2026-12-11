package com.nickalie.ngteams.ui.chats

import com.nickalie.ngteams.core.ffi.ChatViewInterface
import com.nickalie.ngteams.core.ffi.ViewPlace

/** How an open target names a channel: its posts. */
private const val CHANNEL_PREFIX = "channel|"

/** How an open target names a post's thread in a channel. */
private const val THREAD_PREFIX = "thread|"

/** The open target of the channel [id]: its posts. */
fun channelTarget(id: String): String = CHANNEL_PREFIX + id

/** The open target of the thread of [post] in the channel [channel]. */
fun threadTarget(
    channel: String,
    post: String,
): String = "$THREAD_PREFIX$channel|$post"

/** What an open target names: a chat by its id, a channel's posts, or a post's thread in a channel. */
sealed interface Target {
    data class Chat(
        val id: String,
    ) : Target

    data class Channel(
        val id: String,
    ) : Target

    data class Thread(
        val channel: String,
        val post: String,
    ) : Target

    companion object {
        /** The target that [open] names; a target in no known form is a chat. */
        fun of(open: String): Target {
            val thread = open.removePrefix(THREAD_PREFIX).split('|', limit = 2)
            return when {
                open.startsWith(CHANNEL_PREFIX) -> Channel(open.removePrefix(CHANNEL_PREFIX))
                open.startsWith(THREAD_PREFIX) && thread.size == 2 -> Thread(thread[0], thread[1])
                else -> Chat(open)
            }
        }
    }
}

/** The view of the open target [open]. */
fun ChatSource.view(open: String): ChatViewInterface =
    when (val target = Target.of(open)) {
        is Target.Chat -> open(target.id)
        is Target.Channel -> openChannel(target.id)
        is Target.Thread -> openThread(target.channel, target.post)
    }

/** Where "Back" goes from the open target [open]: a thread back to its channel, anything else to the lists. */
fun backFrom(open: String): String? =
    when (val target = Target.of(open)) {
        is Target.Thread -> channelTarget(target.channel)
        is Target.Chat, is Target.Channel -> null
    }

/** Where the open target [open] shows, before its view says it. */
internal fun placeOf(open: String): ViewPlace =
    when (Target.of(open)) {
        is Target.Chat -> ViewPlace.CHAT
        is Target.Channel -> ViewPlace.CHANNEL
        is Target.Thread -> ViewPlace.THREAD
    }
