package com.nickalie.ngteams.ui

import com.nickalie.ngteams.core.ffi.Again
import com.nickalie.ngteams.core.ffi.Block
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.Cell
import com.nickalie.ngteams.core.ffi.ChatHeader
import com.nickalie.ngteams.core.ffi.ChatItem
import com.nickalie.ngteams.core.ffi.ChatKind
import com.nickalie.ngteams.core.ffi.ChatList
import com.nickalie.ngteams.core.ffi.ChatPage
import com.nickalie.ngteams.core.ffi.ChatRow
import com.nickalie.ngteams.core.ffi.ChatViewInterface
import com.nickalie.ngteams.core.ffi.ClockRecord
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.Face
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.MentionTarget
import com.nickalie.ngteams.core.ffi.MessageActions
import com.nickalie.ngteams.core.ffi.MessageRow
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.Older
import com.nickalie.ngteams.core.ffi.PersonChoice
import com.nickalie.ngteams.core.ffi.Picture
import com.nickalie.ngteams.core.ffi.Presence
import com.nickalie.ngteams.core.ffi.ReactionChip
import com.nickalie.ngteams.core.ffi.ReactionChoice
import com.nickalie.ngteams.core.ffi.Replies
import com.nickalie.ngteams.core.ffi.Replying
import com.nickalie.ngteams.core.ffi.SendNote
import com.nickalie.ngteams.core.ffi.Span
import com.nickalie.ngteams.core.ffi.TeamList
import com.nickalie.ngteams.core.ffi.TextSize
import com.nickalie.ngteams.core.ffi.ViewPlace
import com.nickalie.ngteams.ui.chats.ChatSource
import com.nickalie.ngteams.ui.chats.channelTarget
import com.nickalie.ngteams.ui.chats.threadTarget
import kotlinx.coroutines.CompletableDeferred

/** A made-up PNG of 96 by 64 pixels in one colour (the facade's test peer sends the same one). */
@Suppress("MagicNumber") // the bytes of a file
val PNG: ByteArray =
    intArrayOf(
        0x89,
        0x50,
        0x4e,
        0x47,
        0x0d,
        0x0a,
        0x1a,
        0x0a,
        0x00,
        0x00,
        0x00,
        0x0d,
        0x49,
        0x48,
        0x44,
        0x52,
        0x00,
        0x00,
        0x00,
        0x60,
        0x00,
        0x00,
        0x00,
        0x40,
        0x08,
        0x02,
        0x00,
        0x00,
        0x00,
        0x6a,
        0x56,
        0xe5,
        0x59,
        0x00,
        0x00,
        0x00,
        0x69,
        0x49,
        0x44,
        0x41,
        0x54,
        0x78,
        0xda,
        0xed,
        0xd0,
        0x31,
        0x0d,
        0x00,
        0x00,
        0x08,
        0x03,
        0xb0,
        0xf9,
        0xe4,
        0x40,
        0x2e,
        0xb6,
        0x70,
        0xc0,
        0xcd,
        0xd1,
        0xa4,
        0x0a,
        0x9a,
        0xea,
        0xe1,
        0x10,
        0x05,
        0x82,
        0x04,
        0x09,
        0x12,
        0x24,
        0x48,
        0x90,
        0x20,
        0x41,
        0x08,
        0x12,
        0x24,
        0x48,
        0x90,
        0x20,
        0x41,
        0x82,
        0x04,
        0x21,
        0x48,
        0x90,
        0x20,
        0x41,
        0x82,
        0x04,
        0x09,
        0x12,
        0x84,
        0x20,
        0x41,
        0x82,
        0x04,
        0x09,
        0x12,
        0x24,
        0x48,
        0x90,
        0x20,
        0x04,
        0x09,
        0x12,
        0x24,
        0x48,
        0x90,
        0x20,
        0x41,
        0x82,
        0x10,
        0x24,
        0x48,
        0x90,
        0x20,
        0x41,
        0x82,
        0x04,
        0x09,
        0x42,
        0x90,
        0x20,
        0x41,
        0x82,
        0x04,
        0x09,
        0x12,
        0x24,
        0x48,
        0x10,
        0x82,
        0x04,
        0x09,
        0x12,
        0xf4,
        0xcf,
        0x02,
        0x92,
        0x6b,
        0x1a,
        0x1d,
        0xdf,
        0x6f,
        0x6f,
        0x42,
        0x00,
        0x00,
        0x00,
        0x00,
        0x49,
        0x45,
        0x4e,
        0x44,
        0xae,
        0x42,
        0x60,
        0x82,
    ).map { it.toByte() }.toByteArray()

const val PICTURE_SRC = "https://chat.example.test/ams/v1/objects/0-own-d1-made/views/imgo"

fun face(name: String): Face =
    Face(
        initials =
            name
                .split(' ')
                .mapNotNull { it.firstOrNull()?.uppercaseChar() }
                .take(2)
                .joinToString(""),
        colour = (name.sumOf { it.code } % 6).toUByte(),
        bot = false,
    )

@Suppress("LongParameterList") // a made-up row: each field a test sets has its own default
fun chatRow(
    id: String,
    name: String,
    preview: String,
    time: String,
    unread: Long = 0,
    kind: ChatKind = ChatKind.ONE_TO_ONE,
    presence: Presence = Presence.UNKNOWN,
    faces: List<Face> = listOf(face(name)),
    muted: Boolean = false,
) = ChatRow(
    id = id,
    kind = kind,
    name = name,
    faces = faces,
    preview = preview,
    time = time,
    unread = unread.toULong(),
    partner = if (kind == ChatKind.ONE_TO_ONE) "8:orgid:$id" else null,
    presence = presence,
    muted = muted,
)

/** A list with favourites and each kind of row. */
fun sampleList(): ChatList {
    val favorites =
        listOf(
            chatRow("notes", "Alex Example (You)", "Remember the made-up plan", "Mon", kind = ChatKind.NOTES),
        )
    val chats =
        listOf(
            chatRow(
                "sam",
                "Sam Example",
                "Hello from the e2e harness",
                "14:05",
                unread = 2,
                presence = Presence.AVAILABLE,
            ),
            chatRow(
                "group",
                "Cleo, Dee, and Sam",
                "Dee: the made-up report is ready",
                "13:40",
                unread = 120,
                kind = ChatKind.GROUP,
                faces = listOf(face("Cleo Sea"), face("Dee Example")),
            ),
            chatRow(
                "meet",
                "Weekly made-up sync",
                "Meeting ended: 32m 10s",
                "Yesterday",
                kind = ChatKind.MEETING,
                faces = emptyList(),
            ),
            chatRow("busy", "Ben Bee", "You: see you then", "Sat", presence = Presence.BUSY),
            chatRow("away", "Eve Example", "On my way", "Fri", presence = Presence.AWAY),
            chatRow("dnd", "Finn Example", "Later please", "Thu", presence = Presence.DO_NOT_DISTURB),
            chatRow(
                "quiet",
                "Hana Example",
                "A muted made-up chat",
                "Thu",
                unread = 4,
                presence = Presence.AVAILABLE,
                muted = true,
            ),
            chatRow(
                "off",
                "Gail Example",
                "A very long made-up preview line that runs past the edge of the row",
                "1 Nov",
                presence = Presence.OFFLINE,
            ),
        )
    return ChatList(favorites = favorites, chats = chats, unreadChats = 2u)
}

fun text(
    text: String,
    marks: List<Mark> = emptyList(),
    link: String? = null,
    mention: Boolean = false,
) = Span(
    text = text,
    marks = marks,
    link = link,
    mention = mention,
    color = null,
    highlight = null,
    size = TextSize.NORMAL,
)

fun line(
    vararg spans: Span,
    quote: Int = 0,
    list: Int = 0,
    mark: String? = null,
    heading: Int = 0,
) = Block.Text(
    spans = spans.toList(),
    heading = heading.toUByte(),
    indent = 0u,
    list = list.toUByte(),
    mark = mark,
    quote = quote.toUByte(),
)

@Suppress("LongParameterList") // a made-up message: each field a test sets has its own default
fun message(
    id: String,
    sender: String,
    time: String,
    vararg blocks: Block,
    own: Boolean = false,
    header: Boolean = true,
    edited: Boolean = false,
    reactions: List<ReactionChip> = emptyList(),
    note: SendNote? = null,
    pending: Boolean = false,
    replies: Replies? = null,
) = ChatItem.Message(
    MessageRow(
        id = id,
        own = own,
        header = header,
        sender = sender,
        face = face(sender),
        time = time,
        edited = edited,
        blocks = blocks.toList(),
        reactions = reactions,
        actions =
            if (pending) {
                MessageActions(reply = false, react = false, edit = false, delete = false)
            } else {
                MessageActions(reply = true, react = true, edit = own, delete = own)
            },
        note = note,
        pending = pending,
        replies = replies,
    ),
)

fun chip(
    key: String,
    glyph: String,
    count: Int,
    mine: Boolean = false,
) = ReactionChip(key = key, glyph = glyph, count = count.toUInt(), mine = mine, offered = true)

/** A chat with each kind of item and block. */
@Suppress("LongMethod") // one made-up chat, item after item
fun samplePage(): ChatPage {
    val items =
        listOf(
            ChatItem.Day("Yesterday"),
            message(
                "1",
                "Sam Example",
                "Yesterday 16:02",
                line(
                    text("Hello "),
                    text("Alex", mention = true),
                    text(", the "),
                    text("plan", listOf(Mark.BOLD)),
                    text(" is "),
                    text("here", link = "https://example.test/plan"),
                ),
                line(text("first point"), list = 1, mark = "1."),
                line(text("second point"), list = 1, mark = "2."),
            ),
            message(
                "2",
                "Sam Example",
                "Yesterday 16:03",
                line(text("struck", listOf(Mark.STRIKE)), text(" and "), text("italic", listOf(Mark.ITALIC))),
                header = false,
                edited = true,
            ),
            ChatItem.Event("3", "Meeting ended: 32m 10s", "Yesterday 17:00"),
            ChatItem.Day("Today"),
            message(
                "4",
                "Alex Example",
                "09:12",
                Block.QuoteHeader(name = "Sam Example", time = "11/30/2026 16:02", forwarded = false, quote = 1u),
                line(text("the plan is here"), quote = 1),
                line(text("Thanks, I read it.")),
                own = true,
                edited = true,
            ),
            ChatItem.NewMessages("New messages"),
            message(
                "5",
                "Sam Example",
                "14:05",
                line(text("A made-up picture:")),
                Block.Picture(src = PICTURE_SRC, alt = "image", width = 96u, height = 64u, quote = 0u),
                Block.Code(text = "let made_up = 1;", quote = 0u),
                Block.Table(
                    rows =
                        listOf(
                            listOf(Cell(true, listOf(text("Name"))), Cell(true, listOf(text("Count")))),
                            listOf(Cell(false, listOf(text("made-up"))), Cell(false, listOf(text("2")))),
                        ),
                    quote = 0u,
                ),
            ),
            message(
                "6",
                "Sam Example",
                "14:06",
                line(text("This message was deleted", listOf(Mark.ITALIC))),
                header = false,
            ),
        )
    return ChatPage(
        header =
            ChatHeader(
                "Sam Example",
                ChatKind.ONE_TO_ONE,
                listOf(face("Sam Example")),
                "8:orgid:sam",
                Presence.AVAILABLE,
                false,
            ),
        place = ViewPlace.CHAT,
        channel = null,
        items = items,
        beginning = true,
        newest = "6",
        newestReadable = "6",
    )
}

/** A chat view of a test: it answers [pages] in order (the last one again), and records each call. */
class FakeChatView(
    private val chat: String,
    vararg pages: ChatPage,
) : ChatViewInterface {
    val pages = ArrayDeque(pages.toList())
    val calls = mutableListOf<String>()

    /** The drafts sent, with the message each replied to or edited. */
    val sent = mutableListOf<Pair<Draft, String?>>()

    /** What [send] throws, if anything. */
    var refusal: MobileException? = null

    /** What [send] waits for after it was called, if anything. */
    var gate: CompletableDeferred<Unit>? = null

    /** Who [mentionCandidates] offers. */
    var candidates = listOf(candidate("Sam Example"), candidate("Cleo Sea"))

    /** What [editDraft] loads. */
    var loaded: Draft? = Draft("Thanks, I read it.", emptyList(), emptyList(), emptyList(), emptyList())

    override suspend fun send(
        draft: Draft,
        replyTo: String?,
    ) {
        calls += "send ${replyTo.orEmpty()}".trim()
        gate?.await()
        refusal?.let { throw it }
        sent += draft to replyTo
    }

    override suspend fun edit(
        messageId: String,
        draft: Draft,
    ) {
        calls += "edit $messageId"
        sent += draft to messageId
    }

    override suspend fun editDraft(messageId: String): Draft? {
        calls += "editDraft $messageId"
        return loaded
    }

    override suspend fun delete(messageId: String) {
        calls += "delete $messageId"
    }

    override suspend fun react(
        messageId: String,
        key: String,
    ) {
        calls += "react $messageId $key"
    }

    override suspend fun replying(messageId: String): Replying {
        calls += "replying $messageId"
        return Replying(messageId, "Sam Example", "the plan is here")
    }

    override suspend fun quickReactions(): List<ReactionChoice> =
        listOf(
            ReactionChoice("like", "\uD83D\uDC4D", "Like"),
            ReactionChoice("heart", "\u2764\uFE0F", "Heart"),
            ReactionChoice("laugh", "\uD83D\uDE06", "Laugh"),
            ReactionChoice("surprised", "\uD83D\uDE2E", "Surprised"),
            ReactionChoice("sad", "\uD83D\uDE41", "Sad"),
            ReactionChoice("angry", "\uD83D\uDE20", "Angry"),
        )

    override suspend fun mentionCandidates(query: String): List<Candidate> {
        calls += "mentions $query"
        return candidates.filter { it.name.contains(query, ignoreCase = true) }
    }

    override suspend fun typing(): Boolean {
        calls += "typing"
        return true
    }

    override suspend fun resend(row: Long) {
        calls += "resend $row"
    }

    var older = Older.BEGINNING

    /** What the next calls of [older] answer, before [older]. */
    val olders = ArrayDeque<Older>()

    override fun id() = chat

    override suspend fun older(): Older {
        calls += "older"
        return olders.removeFirstOrNull() ?: older
    }

    override suspend fun page(clock: ClockRecord): ChatPage {
        calls += "page"
        return if (pages.size > 1) pages.removeFirst() else pages.firstOrNull() ?: throw MobileException.Stopped()
    }

    override suspend fun read(): Boolean {
        calls += "read"
        return true
    }

    override suspend fun sync() {
        calls += "sync"
    }

    override suspend fun typingLine(who: List<String>): String? =
        who
            .takeIf {
                it.isNotEmpty()
            }?.let { "${it.joinToString(" and ")} is typing…" }
}

/** The chats of a test account: [list], a view per chat, and the made-up picture at [PICTURE_SRC]. */
class FakeChatSource(
    var list: ChatList = sampleList(),
    private val views: Map<String, FakeChatView> = emptyMap(),
    var teamList: TeamList = sampleTeams(),
) : ChatSource {
    val calls = mutableListOf<String>()

    override suspend fun chats(clock: ClockRecord): ChatList {
        calls += "chats"
        return list
    }

    /** What [sync] throws, if a test set it. */
    var syncFails: MobileException? = null

    override suspend fun sync() {
        calls += "sync"
        syncFails?.let { throw it }
    }

    override fun open(id: String): ChatViewInterface {
        calls += "open $id"
        return views[id] ?: FakeChatView(id, samplePage())
    }

    override suspend fun picture(src: String): Picture? = if (src == PICTURE_SRC) Picture(PNG, "image/png") else null

    override suspend fun teams(): TeamList {
        calls += "teams"
        return teamList
    }

    override fun openChannel(id: String): ChatViewInterface {
        calls += "channel $id"
        return views[channelTarget(id)] ?: FakeChatView(id, channelPage())
    }

    override fun openThread(
        channel: String,
        post: String,
    ): ChatViewInterface {
        calls += "thread $channel $post"
        return views[threadTarget(channel, post)] ?: FakeChatView(channel, threadPage())
    }

    override suspend fun teamPicture(team: String): Picture? = null

    /** Who the "To:" line offers. */
    var people = listOf(person("Cleo Sea", "Made-up designer"), person("Dee Example", "dee@example.test"))

    /** The chats started: the people, the group name and the draft. */
    val started = mutableListOf<Triple<List<String>, String?, Draft>>()

    /** What [startChat] waits for after it was called, if anything. */
    var startGate: CompletableDeferred<Unit>? = null

    /** What [startChat] throws after its gate, if anything. */
    var startFailure: MobileException? = null

    override suspend fun findPeople(
        query: String,
        clock: ClockRecord,
    ): List<PersonChoice> {
        calls += "people $query"
        return people.filter { it.name.contains(query, ignoreCase = true) }
    }

    override suspend fun startChat(
        people: List<String>,
        topic: String?,
        draft: Draft,
        clock: ClockRecord,
    ): String {
        started += Triple(people, topic, draft)
        startGate?.await()
        startFailure?.let { throw it }
        return "new-chat"
    }
}

fun candidate(name: String) =
    Candidate(
        mri = "8:orgid:${name.substringBefore(' ').lowercase()}",
        name = name,
        detail = null,
        face = face(name),
        presence = Presence.AVAILABLE,
        kind = MentionTarget.PERSON,
    )

fun person(
    name: String,
    detail: String?,
) = PersonChoice(
    mri = "8:orgid:${name.substringBefore(' ').lowercase()}",
    name = name,
    detail = detail,
    face = face(name),
    presence = Presence.UNKNOWN,
)

/** [samplePage] with reactions on Sam's first message and a post of Alex that failed and waits to be sent again. */
fun writesPage(): ChatPage {
    val page = samplePage()
    val items =
        page.items.map { item ->
            if (item !is ChatItem.Message) return@map item
            when (item.message.id) {
                "1" -> {
                    ChatItem.Message(
                        item.message.copy(
                            reactions =
                                listOf(chip("like", "👍", 2, mine = true), chip("heart", "❤️", 1)),
                        ),
                    )
                }

                "4" -> {
                    ChatItem.Message(
                        item.message.copy(
                            note =
                                SendNote(
                                    row = 7L,
                                    text = "Failed to send",
                                    problem = true,
                                    again = Again.YES,
                                    warning = null,
                                ),
                        ),
                    )
                }

                else -> {
                    item
                }
            }
        }
    return page.copy(items = items)
}
