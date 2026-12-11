package com.nickalie.ngteams.ui.chats

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.ChatHeader
import com.nickalie.ngteams.core.ffi.ChatItem
import com.nickalie.ngteams.core.ffi.ChatPage
import com.nickalie.ngteams.core.ffi.ChatViewInterface
import com.nickalie.ngteams.core.ffi.MessageRow
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.Older
import com.nickalie.ngteams.core.ffi.Presence
import com.nickalie.ngteams.core.ffi.ViewPlace
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.compose.Composer
import com.nickalie.ngteams.ui.compose.ComposerState
import com.nickalie.ngteams.ui.teams.ChannelTop
import com.nickalie.ngteams.ui.teams.Post
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

internal val HeaderHeight = 56.dp
internal val SenderFace = 32.dp
internal val BubbleMax = 300.dp

/** How long the chat must show at its newest message before a read receipt goes, as on the desktop. */
private const val READ_DEBOUNCE_MS = 1_000L

/** How close to the top the list must come for older messages to load. */
private const val OLDER_AT = 3

/** How many items from the newest the list still counts as at its newest. */
internal const val NEAR_END = 3

/** How often the typing line looks for signals that ended. */
internal const val TYPING_TICK_MS = 1_000L

/** Where the older history stands. */
internal enum class History { More, Loading, Nothing, Beginning }

/**
 * One open chat of [live], read only, as the desktop's chat view shows it: its header (avatar, name, presence), its
 * messages oldest first with day separators, the "New messages" divider and each sender's group, older messages as
 * the list nears its top, the typing line, and "Jump to newest" while the list is scrolled up. A new message scrolls
 * in while the list is at its newest. While the chat shows at its newest message, the read receipt goes. [composer] is
 * the chat's box, which the caller keeps with its draft while the chat does not show.
 *
 * [chat] is an open target ([Target]): a team's channel shows the same way, with its team and name on top, its posts
 * as cards with their replies summed up under them and "Reply" ([onOpenThread] opens the post's thread), and its box
 * "Message in <channel>"; a post's thread shows the post on top, its replies under it, and its box "Reply in thread".
 */
@Composable
fun ChatScreen(
    live: LiveAccount,
    chat: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    composer: ComposerState = remember(live, chat) { ComposerState() },
    onOpenThread: (String) -> Unit = {},
) {
    BackHandler(onBack = onBack)
    val context = LocalContext.current
    val view: ChatViewInterface = remember(live, chat) { live.source.view(chat) }
    var page: ChatPage? by remember(view) { mutableStateOf(null) }
    var history by remember(view) { mutableStateOf(History.More) }
    var held by remember(view) { mutableIntStateOf(0) }
    var settled by remember(view) { mutableStateOf(false) }
    // the caller can show another target in the same place: its list starts at its own place
    val list = rememberSaveable(chat, saver = LazyListState.Saver) { LazyListState() }
    LaunchedEffect(view) {
        try {
            view.sync()
        } catch (_: MobileException) {
            // the stored messages show; the catch-up brings the rest
        }
    }
    LaunchedEffect(view, live.revision, held) {
        try {
            page = view.page(deviceClock(context))
        } catch (_: MobileException) {
            // the engine stopped: what shows stays until the run ends
        }
    }
    OlderHistory(view, list, page.takeIf { settled }, onHistory = { history = it }, onHold = { held += 1 })
    FollowNewest(list, page, onSettle = { settled = true })
    ReadReceipts(view, list, page)
    val place = page?.place ?: placeOf(chat)
    val writes = rememberChatWrites(view, composer, onOpenThread.takeIf { place == ViewPlace.CHANNEL })
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .testTag("chat"),
    ) {
        val shown = page
        val channel = shown?.channel
        if (shown != null && channel != null) {
            ChannelTop(shown.header.name, channel, live.teamPictures, onBack)
        } else {
            Header(page?.header, onBack)
        }
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        Box(modifier = Modifier.weight(1f)) {
            page?.let { Messages(it, if (it.beginning) History.Beginning else history, list, live.pictures, writes) }
            JumpToNewest(list, page, Modifier.align(Alignment.BottomCenter))
        }
        if (place == ViewPlace.CHAT) TypingLine(live, view, chat)
        Composer(composer, writes, placeholder = placeholder(place, channel?.name))
    }
    writes.Overlays()
}

/**
 * Loads older messages while the list is near its top, until the chat's beginning: again after each load that brought
 * some (also when none of them shows, as a thread's events), and again when the list comes back near its top.
 */
@Composable
private fun OlderHistory(
    view: ChatViewInterface,
    list: LazyListState,
    page: ChatPage?,
    onHistory: (History) -> Unit,
    onHold: () -> Unit,
) {
    val nearTop by remember(list) { derivedStateOf { list.firstVisibleItemIndex <= OLDER_AT } }
    val beginning = page?.beginning == true
    val told by rememberUpdatedState(onHistory)
    val reread by rememberUpdatedState(onHold)
    var loads by remember(view) { mutableIntStateOf(0) }
    LaunchedEffect(view, nearTop, beginning, page != null, loads) {
        if (beginning) {
            told(History.Beginning)
            return@LaunchedEffect
        }
        if (page == null || !nearTop) return@LaunchedEffect
        told(History.Loading)
        val older =
            try {
                view.older()
            } catch (_: MobileException) {
                Older.NOTHING
            }
        told(
            when (older) {
                Older.LOADED -> History.More
                Older.NOTHING -> History.Nothing
                Older.BEGINNING -> History.Beginning
            },
        )
        reread()
        if (older == Older.LOADED) loads++
    }
}

/**
 * Scrolls to the newest message when the chat first shows ([onSettle] then), and when a new one comes while the list
 * is there.
 */
@Composable
private fun FollowNewest(
    list: LazyListState,
    page: ChatPage?,
    onSettle: () -> Unit,
) {
    var shown: String? by remember(list) { mutableStateOf(null) }
    val newest = page?.newest
    val settled by rememberUpdatedState(onSettle)
    LaunchedEffect(list, newest) {
        if (newest == null) return@LaunchedEffect
        // the list lays the page's items (and its top) out after this composition
        val count = page.items.size + 1
        val last = snapshotFlow { list.layoutInfo.totalItemsCount }.first { it == count } - 1
        val atEnd =
            list.layoutInfo.visibleItemsInfo
                .lastOrNull()
                ?.index
                ?.let { it >= last - NEAR_END } ?: true
        if (shown == null) {
            list.scrollToItem(last)
            settled()
        } else if (newest != shown && (atEnd || ownNewest(page))) {
            list.animateScrollToItem(last)
        }
        shown = newest
    }
    KeepAtEnd(list)
}

/** The account's own message is the newest: what the user just sent shows, as in Teams. */
private fun ownNewest(page: ChatPage): Boolean =
    (page.items.lastOrNull { it is ChatItem.Message } as? ChatItem.Message)?.message?.own == true

private fun lastShows(list: LazyListState): Boolean {
    val info = list.layoutInfo
    return info.totalItemsCount == 0 || (info.visibleItemsInfo.lastOrNull()?.index ?: 0) >= info.totalItemsCount - 1
}

/** A list at its end stays there when it gets shorter: the keyboard, a reply's bar or the format bar opens. */
@Composable
private fun KeepAtEnd(list: LazyListState) {
    LaunchedEffect(list) {
        var height = list.layoutInfo.viewportSize.height
        var atEnd = !list.canScrollForward
        snapshotFlow { list.layoutInfo.viewportSize.height to lastShows(list) }.collect { (now, end) ->
            val count = list.layoutInfo.totalItemsCount
            if (now < height && atEnd && count > 0) {
                list.scrollToItem(count - 1)
            } else {
                atEnd = end
            }
            height = now
        }
    }
}

/** While the chat shows at its newest message and the app is in front, the read receipt goes. */
@Composable
private fun ReadReceipts(
    view: ChatViewInterface,
    list: LazyListState,
    page: ChatPage?,
) {
    val lifecycle by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val atNewest by remember(list) { derivedStateOf { !list.canScrollForward } }
    val front = lifecycle.isAtLeast(Lifecycle.State.RESUMED)
    val shows = page != null
    val readable = page?.newestReadable
    LaunchedEffect(view, shows, readable, atNewest, front) {
        if (!shows || !atNewest || !front) return@LaunchedEffect
        delay(READ_DEBOUNCE_MS)
        try {
            view.read()
        } catch (_: MobileException) {
            // the next change or showing tries again
        }
    }
}

@Composable
private fun Messages(
    page: ChatPage,
    history: History,
    list: LazyListState,
    pictures: Pictures,
    taps: MessageTaps,
    modifier: Modifier = Modifier,
) {
    LazyColumn(
        state = list,
        modifier = modifier.fillMaxSize().testTag("chat-messages"),
        contentPadding = PaddingValues(vertical = 8.dp),
    ) {
        item(key = "top") { Top(history, place = page.place) }
        val post = page.channel?.post
        items(page.items, key = ::itemKey) { item ->
            when (item) {
                is ChatItem.Day -> {
                    CenteredLine(item.label, Modifier.testTag("chat-day"))
                }

                is ChatItem.NewMessages -> {
                    NewMessages(item.label)
                }

                is ChatItem.Event -> {
                    CenteredLine("${item.text} · ${item.time}", Modifier.testTag("chat-event"))
                }

                is ChatItem.Message -> {
                    when {
                        page.place == ViewPlace.CHANNEL -> Post(item.message, pictures, taps, replyable = true)
                        item.message.id == post -> Post(item.message, pictures, taps, replyable = false)
                        else -> Message(item.message, pictures, taps = taps)
                    }
                }
            }
        }
    }
}

private fun itemKey(item: ChatItem): String =
    when (item) {
        is ChatItem.Day -> "day-${item.label}"
        is ChatItem.NewMessages -> "new-messages"
        is ChatItem.Event -> "event-${item.id}"
        is ChatItem.Message -> "message-${item.message.id}"
    }

/** What the box says while it is empty: a chat's default, a channel's "Message in <channel>", a thread's own. */
@Composable
private fun placeholder(
    place: ViewPlace,
    channel: String?,
): String? =
    when (place) {
        ViewPlace.CHAT -> {
            null
        }

        ViewPlace.CHANNEL -> {
            if (channel.isNullOrEmpty()) {
                stringResource(R.string.channel_placeholder_unnamed)
            } else {
                stringResource(R.string.channel_placeholder, channel)
            }
        }

        ViewPlace.THREAD -> {
            stringResource(R.string.thread_placeholder)
        }
    }
