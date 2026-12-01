package com.nickalie.ngteams.ui.chats

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.lazy.rememberLazyListState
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
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

private val HeaderHeight = 56.dp
private val SenderFace = 32.dp
private val BubbleMax = 300.dp

/** How long the chat must show at its newest message before a read receipt goes, as on the desktop. */
private const val READ_DEBOUNCE_MS = 1_000L

/** How close to the top the list must come for older messages to load. */
private const val OLDER_AT = 3

/** How many items from the newest the list still counts as at its newest. */
private const val NEAR_END = 3

/** How often the typing line looks for signals that ended. */
private const val TYPING_TICK_MS = 1_000L

/** Where the older history stands. */
private enum class History { More, Loading, Nothing, Beginning }

/**
 * One open chat of [live], read only, as the desktop's chat view shows it: its header (avatar, name, presence), its
 * messages oldest first with day separators, the "New messages" divider and each sender's group, older messages as
 * the list nears its top, the typing line, and "Jump to newest" while the list is scrolled up. A new message scrolls
 * in while the list is at its newest. While the chat shows at its newest message, the read receipt goes.
 */
@Composable
fun ChatScreen(
    live: LiveAccount,
    chat: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    BackHandler(onBack = onBack)
    val context = LocalContext.current
    val view: ChatViewInterface = remember(live, chat) { live.source.open(chat) }
    var page: ChatPage? by remember(view) { mutableStateOf(null) }
    var history by remember(view) { mutableStateOf(History.More) }
    var held by remember(view) { mutableIntStateOf(0) }
    var settled by remember(view) { mutableStateOf(false) }
    val list = rememberLazyListState()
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
    OlderHistory(view, list, page.takeIf { settled }, onHistory = { history = it }, onHeld = { held += 1 })
    FollowNewest(list, page, onSettled = { settled = true })
    ReadReceipts(view, list, page)
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .testTag("chat"),
    ) {
        Header(page?.header, onBack)
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        Box(modifier = Modifier.weight(1f)) {
            page?.let { Messages(it, history, list, live.pictures) }
            JumpToNewest(list, page, Modifier.align(Alignment.BottomCenter))
        }
        TypingLine(live, view, chat)
    }
}

/**
 * Loads older messages while the list is near its top, until the chat's beginning: again after each load that brought
 * some (the page grows), and again when the list comes back near its top.
 */
@Composable
private fun OlderHistory(
    view: ChatViewInterface,
    list: LazyListState,
    page: ChatPage?,
    onHistory: (History) -> Unit,
    onHeld: () -> Unit,
) {
    val nearTop by remember(list) { derivedStateOf { list.firstVisibleItemIndex <= OLDER_AT } }
    val beginning = page?.beginning == true
    val told by rememberUpdatedState(onHistory)
    val reread by rememberUpdatedState(onHeld)
    LaunchedEffect(view, nearTop, beginning, page?.items?.size) {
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
    }
}

/**
 * Scrolls to the newest message when the chat first shows ([onSettled] then), and when a new one comes while the list
 * is there.
 */
@Composable
private fun FollowNewest(
    list: LazyListState,
    page: ChatPage?,
    onSettled: () -> Unit,
) {
    var shown: String? by remember { mutableStateOf(null) }
    val newest = page?.newest
    val settled by rememberUpdatedState(onSettled)
    LaunchedEffect(newest) {
        if (newest == null) return@LaunchedEffect
        // the list lays the page's items (and its top) out after this composition
        val count = page.items.size + 1
        val last = snapshotFlow { list.layoutInfo.totalItemsCount }.first { it == count } - 1
        val atEnd = list.layoutInfo.visibleItemsInfo.lastOrNull()?.index?.let { it >= last - NEAR_END } ?: true
        if (shown == null) {
            list.scrollToItem(last)
            settled()
        } else if (newest != shown && atEnd) {
            list.animateScrollToItem(last)
        }
        shown = newest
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
    LaunchedEffect(view, page?.newest, atNewest, front) {
        if (page == null || !atNewest || !front) return@LaunchedEffect
        delay(READ_DEBOUNCE_MS)
        try {
            view.read()
        } catch (_: MobileException) {
            // the next change or showing tries again
        }
    }
}

@Composable
private fun Header(
    header: ChatHeader?,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.fillMaxWidth().height(HeaderHeight).padding(end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        IconButton(onClick = onBack, modifier = Modifier.testTag("chat-back")) {
            Icon(
                imageVector = Glyphs.ArrowLeft,
                contentDescription = stringResource(R.string.chat_back),
                tint = MaterialTheme.colorScheme.onBackground,
            )
        }
        if (header != null) {
            Avatar(header.faces, SenderFace, kind = header.kind, presence = header.presence)
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = header.name,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.onBackground,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.testTag("chat-title"),
                )
                if (header.partner != null && header.presence != Presence.UNKNOWN) {
                    Text(
                        text = stringResource(presenceLabel(header.presence)),
                        style = MaterialTheme.typography.labelSmall,
                        color = LocalTeamsPalette.current.mutedForeground,
                    )
                }
            }
        }
    }
}

@Composable
private fun Messages(
    page: ChatPage,
    history: History,
    list: LazyListState,
    pictures: Pictures,
    modifier: Modifier = Modifier,
) {
    LazyColumn(
        state = list,
        modifier = modifier.fillMaxSize().testTag("chat-messages"),
        contentPadding = PaddingValues(vertical = 8.dp),
    ) {
        item(key = "top") { Top(history) }
        items(page.items, key = ::itemKey) { item ->
            when (item) {
                is ChatItem.Day -> CenteredLine(item.label, Modifier.testTag("chat-day"))
                is ChatItem.NewMessages -> NewMessages(item.label)
                is ChatItem.Event -> CenteredLine("${item.text} · ${item.time}", Modifier.testTag("chat-event"))
                is ChatItem.Message -> Message(item.message, pictures)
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

/** The list's top: older messages load, or the chat's beginning. */
@Composable
private fun Top(
    history: History,
    modifier: Modifier = Modifier,
) {
    val words =
        when (history) {
            History.More, History.Loading -> R.string.chat_loading_older
            History.Nothing -> R.string.chat_no_older
            History.Beginning -> R.string.chat_beginning
        }
    CenteredLine(stringResource(words), modifier.testTag("chat-top-${history.name.lowercase()}"))
}

@Composable
private fun CenteredLine(
    text: String,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelMedium,
        color = LocalTeamsPalette.current.mutedForeground,
        textAlign = TextAlign.Center,
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

/** The divider before the first unread message: a rule on each side of its label, in the brand colour. */
@Composable
private fun NewMessages(
    label: String,
    modifier: Modifier = Modifier,
) {
    val brand = MaterialTheme.colorScheme.primary
    Row(
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp).testTag("new-messages"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        HorizontalDivider(modifier = Modifier.weight(1f), color = brand)
        Text(text = label, style = MaterialTheme.typography.labelSmall, color = brand)
        HorizontalDivider(modifier = Modifier.weight(1f), color = brand)
    }
}

/**
 * One message: someone else's on the left under their face, name and time (the first of their group); the account's
 * own on the right in its tint. "Edited" follows the time.
 */
@Composable
private fun Message(
    message: MessageRow,
    pictures: Pictures,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    val top = if (message.header) 8.dp else 2.dp
    Row(
        modifier = modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = top).testTag("message"),
        horizontalArrangement = if (message.own) Arrangement.End else Arrangement.Start,
    ) {
        if (!message.own) {
            Box(modifier = Modifier.width(SenderFace)) {
                if (message.header) Avatar(listOf(message.face), SenderFace)
            }
            Spacer(Modifier.width(8.dp))
        }
        Column(horizontalAlignment = if (message.own) Alignment.End else Alignment.Start) {
            if (message.header) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(bottom = 2.dp)) {
                    if (!message.own) {
                        Text(
                            text = message.sender,
                            style = MaterialTheme.typography.labelMedium,
                            color = palette.mutedForeground,
                            modifier = Modifier.testTag("message-sender"),
                        )
                    }
                    Text(text = message.time, style = MaterialTheme.typography.labelMedium, color = palette.mutedForeground)
                    if (message.edited) {
                        Text(
                            text = stringResource(R.string.chat_edited),
                            style = MaterialTheme.typography.labelMedium,
                            color = palette.mutedForeground,
                        )
                    }
                }
            }
            val bubble =
                if (message.own) {
                    Brush.linearGradient(listOf(colors.primaryContainer, lerp(colors.primaryContainer, colors.tertiary, 0.12f)))
                } else {
                    Brush.linearGradient(listOf(colors.surface, colors.surface))
                }
            MessageBlocks(
                blocks = message.blocks,
                pictures = pictures,
                modifier =
                    Modifier
                        .widthIn(max = BubbleMax)
                        .clip(RoundedCornerShape(8.dp))
                        .background(bubble)
                        // High Contrast has no depth: its bubbles take a border, as its panes do
                        .then(
                            if (palette.depth) Modifier else Modifier.border(1.dp, colors.outline, RoundedCornerShape(8.dp)),
                        )
                        .padding(horizontal = 12.dp, vertical = 8.dp)
                        .testTag("message-body"),
            )
        }
    }
}

/** "Jump to newest" over the list's foot while the list is scrolled up from its newest message. */
@Composable
private fun JumpToNewest(
    list: LazyListState,
    page: ChatPage?,
    modifier: Modifier = Modifier,
) {
    val scrolledUp by remember(list) {
        derivedStateOf {
            val last = list.layoutInfo.totalItemsCount - 1
            last > 0 && (list.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: last) < last - NEAR_END
        }
    }
    if (page == null || !scrolledUp) return
    val scope = rememberCoroutineScope()
    val words = stringResource(R.string.chat_jump_to_newest)
    SmallFloatingActionButton(
        onClick = { scope.launch { list.animateScrollToItem(list.layoutInfo.totalItemsCount - 1) } },
        modifier = modifier.padding(bottom = 12.dp).testTag("chat-jump"),
        containerColor = MaterialTheme.colorScheme.surface,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(imageVector = Glyphs.ArrowDown, contentDescription = null, modifier = Modifier.size(16.dp))
            Text(text = words, style = MaterialTheme.typography.labelMedium)
        }
    }
}

/** Who types in [chat] now, under the messages; it goes off with their end of typing or after the timeout. */
@Composable
private fun TypingLine(
    live: LiveAccount,
    view: ChatViewInterface,
    chat: String,
    modifier: Modifier = Modifier,
) {
    val who = live.typing(chat)
    var line: String? by remember(view) { mutableStateOf(null) }
    LaunchedEffect(who) { line = if (who.isEmpty()) null else view.typingLine(who) }
    LaunchedEffect(who.isNotEmpty()) {
        while (who.isNotEmpty()) {
            delay(TYPING_TICK_MS)
            live.expire()
        }
    }
    Text(
        text = line.orEmpty(),
        style = MaterialTheme.typography.labelMedium,
        color = LocalTeamsPalette.current.mutedForeground,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier.fillMaxWidth().height(24.dp).padding(horizontal = 16.dp).testTag("chat-typing"),
    )
}
