package com.nickalie.ngteams.ui.chats

// The parts of an open chat (ChatScreen.kt): its header, its rows, "Jump to newest" and the typing line.

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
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
import com.nickalie.ngteams.core.ffi.SendNote
import com.nickalie.ngteams.core.ffi.ViewPlace
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

@Composable
internal fun Header(
    header: ChatHeader?,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .height(HeaderHeight)
                .padding(end = 16.dp)
                .testTag("chat-header"),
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
            Avatar(header.faces, SenderFace, kind = header.kind, presence = header.presence, muted = header.muted)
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

/** The list's top: older messages load, or the chat's beginning. */
@Composable
internal fun Top(
    history: History,
    modifier: Modifier = Modifier,
    place: ViewPlace = ViewPlace.CHAT,
) {
    // a thread starts at its post, which shows on top: no line, as on the desktop
    if (place == ViewPlace.THREAD && history == History.Beginning) return
    val words =
        when (history) {
            History.More, History.Loading -> {
                R.string.chat_loading_older
            }

            History.Nothing -> {
                R.string.chat_no_older
            }

            History.Beginning -> {
                if (place == ViewPlace.CHANNEL) R.string.channel_beginning else R.string.chat_beginning
            }
        }
    CenteredLine(stringResource(words), modifier.testTag("chat-top-${history.name.lowercase()}"))
}

@Composable
internal fun CenteredLine(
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
internal fun NewMessages(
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

/** What a message's own controls do: the long press, a reaction chip, "Send again", and a channel post's thread. */
internal interface MessageTaps {
    fun open(message: MessageRow)

    /** A channel post's "Reply" or its replies' summary: its thread. */
    fun thread(message: MessageRow) = Unit

    fun react(
        message: MessageRow,
        key: String,
    )

    fun sendAgain(note: SendNote)
}

/** Taps that do nothing: a list that offers no action. */
internal object NoTaps : MessageTaps {
    override fun open(message: MessageRow) = Unit

    override fun react(
        message: MessageRow,
        key: String,
    ) = Unit

    override fun sendAgain(note: SendNote) = Unit
}

/**
 * One message: someone else's on the left under their face, name and time (the first of their group); the account's
 * own on the right in its tint. "Edited" follows the time, or the bubble when no header shows. Its reactions show
 * under the bubble, then where the account's write on it stands. A long press opens its actions.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun Message(
    message: MessageRow,
    pictures: Pictures,
    modifier: Modifier = Modifier,
    taps: MessageTaps = NoTaps,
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
            if (message.header) MessageHeader(message)
            val bubble =
                if (message.own) {
                    Brush.linearGradient(
                        listOf(colors.primaryContainer, lerp(colors.primaryContainer, colors.tertiary, OWN_TINT)),
                    )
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
                            if (palette.depth) {
                                Modifier
                            } else {
                                Modifier.border(
                                    1.dp,
                                    colors.outline,
                                    RoundedCornerShape(8.dp),
                                )
                            },
                        ).combinedClickable(onClick = {}, onLongClick = { taps.open(message) })
                        .padding(horizontal = 12.dp, vertical = 8.dp)
                        .testTag("message-body"),
            )
            if (message.edited && !message.header) {
                EditedMark(Modifier.padding(start = 12.dp, end = 12.dp, top = 2.dp))
            }
            ReactionChips(message, onReact = { key -> taps.react(message, key) })
            message.note?.let { NoteLine(it, onSendAgain = taps::sendAgain) }
        }
    }
}

/** How far the account's own bubble runs into the accent, as on the desktop. */
private const val OWN_TINT = 0.12f

/** A message's header: the sender's name (someone else's), the time and "Edited". */
@Composable
private fun MessageHeader(
    message: MessageRow,
    modifier: Modifier = Modifier,
) {
    val muted = LocalTeamsPalette.current.mutedForeground
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = modifier.padding(bottom = 2.dp)) {
        if (!message.own) {
            Text(
                text = message.sender,
                style = MaterialTheme.typography.labelMedium,
                color = muted,
                modifier = Modifier.testTag("message-sender"),
            )
        }
        Text(text = message.time, style = MaterialTheme.typography.labelMedium, color = muted)
        if (message.edited) EditedMark()
    }
}

/** "Edited": by the time in a message's header, else under its bubble, as the desktop shows it. */
@Composable
private fun EditedMark(modifier: Modifier = Modifier) {
    Text(
        text = stringResource(R.string.chat_edited),
        style = MaterialTheme.typography.labelMedium,
        color = LocalTeamsPalette.current.mutedForeground,
        modifier = modifier.testTag("message-edited"),
    )
}

/** "Jump to newest" over the list's foot while the list is scrolled up from its newest message. */
@Composable
internal fun JumpToNewest(
    list: LazyListState,
    page: ChatPage?,
    modifier: Modifier = Modifier,
) {
    val scrolledUp by remember(list) {
        derivedStateOf {
            val last = list.layoutInfo.totalItemsCount - 1
            last > 0 && (
                list.layoutInfo.visibleItemsInfo
                    .lastOrNull()
                    ?.index ?: last
            ) < last - NEAR_END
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
internal fun TypingLine(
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
        modifier =
            modifier
                .fillMaxWidth()
                .height(24.dp)
                .padding(horizontal = 16.dp)
                .testTag("chat-typing"),
    )
}
