package com.nickalie.ngteams.ui

import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.ChannelHeader
import com.nickalie.ngteams.core.ffi.ChannelKind
import com.nickalie.ngteams.core.ffi.ChannelRow
import com.nickalie.ngteams.core.ffi.ChatHeader
import com.nickalie.ngteams.core.ffi.ChatItem
import com.nickalie.ngteams.core.ffi.ChatKind
import com.nickalie.ngteams.core.ffi.ChatPage
import com.nickalie.ngteams.core.ffi.MentionTarget
import com.nickalie.ngteams.core.ffi.Presence
import com.nickalie.ngteams.core.ffi.Replies
import com.nickalie.ngteams.core.ffi.TeamList
import com.nickalie.ngteams.core.ffi.TeamRow
import com.nickalie.ngteams.core.ffi.TeamsState
import com.nickalie.ngteams.core.ffi.ViewPlace

const val TEAM = "19:made-up-general@thread.tacv2"
const val CHANNEL = "19:made-up-plans@thread.tacv2"
const val PRIVATE_CHANNEL = "19:made-up-private@thread.tacv2"

private const val PLAN = "The made-up plan for the week is in the files."

@Suppress("LongParameterList") // a made-up channel: each field a test sets has its own default
fun channel(
    id: String,
    name: String,
    general: Boolean = false,
    kind: ChannelKind = ChannelKind.STANDARD,
    shown: Boolean = true,
    unread: Long = 0,
) = ChannelRow(id, name, general, kind, shown, unread.toULong())

fun team(
    id: String,
    name: String,
    initials: String,
    vararg channels: ChannelRow,
    archived: Boolean = false,
) = TeamRow(
    id = id,
    name = name,
    initials = initials,
    colour = 0x00208c5cu,
    picture = false,
    archived = archived,
    channels = channels.toList(),
    hiddenChannels = channels.count { !it.shown }.toUInt(),
    unread = channels.any { it.unread > 0u },
)

/** Two teams, one with an unread, a private, a shared and a hidden channel, and a hidden team. */
fun sampleTeams() =
    TeamList(
        state = TeamsState.LISTED,
        note = null,
        teams =
            listOf(
                team(
                    TEAM,
                    "Made-up Team",
                    "MT",
                    channel(TEAM, "General", general = true),
                    channel(CHANNEL, "Plans", unread = 2),
                    channel(PRIVATE_CHANNEL, "Made-up private", kind = ChannelKind.PRIVATE),
                    channel("19:made-up-shared@thread.tacv2", "Made-up shared", kind = ChannelKind.SHARED),
                    channel("19:made-up-quiet@thread.tacv2", "Quiet corner", shown = false),
                ),
                team(
                    "19:made-up-ops@thread.tacv2",
                    "Ops Example",
                    "OE",
                    channel("19:made-up-ops@thread.tacv2", "General", general = true),
                    archived = true,
                ),
            ),
        hidden =
            listOf(
                team(
                    "19:made-up-old@thread.tacv2",
                    "Old Project",
                    "OP",
                    channel("19:made-up-old@thread.tacv2", "General", general = true),
                ),
            ),
    )

fun channelHeader(post: String? = null) =
    ChannelHeader(
        channel = CHANNEL,
        name = "Plans",
        team = TEAM,
        teamName = "Made-up Team",
        teamInitials = "MT",
        teamColour = 0x00208c5cu,
        kind = ChannelKind.STANDARD,
        post = post,
    )

private fun channelTop(title: String) = ChatHeader(title, ChatKind.OTHER, emptyList(), null, Presence.UNKNOWN, false)

/** A channel's posts: one with replies, one without, the account's own. */
fun channelPage() =
    ChatPage(
        header = channelTop("Plans"),
        place = ViewPlace.CHANNEL,
        channel = channelHeader(),
        items =
            listOf(
                ChatItem.Day("Yesterday"),
                message(
                    "101",
                    "Sam Example",
                    "Yesterday 16:02",
                    line(text(PLAN)),
                    replies =
                        Replies(
                            count = 3u,
                            label = "3 replies",
                            last = "Last reply 09:30",
                            faces = listOf(face("Casey Example"), face("Alex Example")),
                        ),
                ),
                ChatItem.Day("Today"),
                message("102", "Casey Example", "08:15", line(text("Who takes the made-up demo?"))),
                message("103", "Alex Example", "09:12", line(text("I do.")), own = true),
            ),
        beginning = true,
        newest = "103",
        newestReadable = "103",
    )

/** A post's thread: the post and two replies. */
fun threadPage() =
    ChatPage(
        header = channelTop("Thread"),
        place = ViewPlace.THREAD,
        channel = channelHeader(post = "101"),
        items =
            listOf(
                ChatItem.Day("Yesterday"),
                message("101", "Sam Example", "Yesterday 16:02", line(text(PLAN))),
                message("104", "Casey Example", "Yesterday 16:10", line(text("Thanks, I read it."))),
                ChatItem.Day("Today"),
                message("105", "Alex Example", "09:30", line(text("Me too.")), own = true),
            ).map { item ->
                if (item is ChatItem.Message) {
                    ChatItem.Message(item.message.copy(actions = item.message.actions.copy(reply = false)))
                } else {
                    item
                }
            },
        beginning = true,
        newest = "105",
        newestReadable = "105",
    )

/** The channel and the team as the mention picker offers them. */
fun placeCandidates() =
    listOf(
        place(CHANNEL, "Plans", "Notify everyone in this channel", MentionTarget.CHANNEL),
        place(TEAM, "Made-up Team", "Notify everyone in this team", MentionTarget.TEAM),
    )

private fun place(
    id: String,
    name: String,
    detail: String,
    kind: MentionTarget,
) = Candidate(id, name, detail, face(name), Presence.UNKNOWN, kind)
