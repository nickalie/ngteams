package com.nickalie.ngteams.ui.chats

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.ChatList
import com.nickalie.ngteams.core.ffi.ChatRow
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.launch

private val RowAvatar = 44.dp
private val ListHeaderHeight = 48.dp

/**
 * The chat list of [live], as the desktop's list shows it: "Favorites" (while it has any) and "Chats", each row with
 * its avatar and presence, its name (bold while unread), its time, its preview line and its unread count. It reads
 * the list again with each change of the account and each time it shows.
 */
@Composable
fun ChatListPane(
    live: LiveAccount,
    onOpen: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    var list: ChatList? by remember(live) { mutableStateOf(null) }
    var resumed by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resumed += 1 }
    LaunchedEffect(live, live.revision, resumed) {
        try {
            val loaded = live.source.chats(deviceClock(context))
            list = loaded
            live.unreadChats = loaded.unreadChats.toLong()
        } catch (_: MobileException) {
            // the engine stopped: the rows shown stay until the run ends
        }
    }
    Column(modifier = modifier.fillMaxSize().testTag("chat-list")) {
        Box(
            modifier = Modifier.fillMaxWidth().height(ListHeaderHeight).padding(horizontal = 16.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            Text(
                text = stringResource(R.string.chats_title),
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onBackground,
            )
        }
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        val shown = list
        when {
            shown == null -> {}

            shown.favorites.isEmpty() && shown.chats.isEmpty() && live.catchUpFailed -> {
                val scope = rememberCoroutineScope()
                ChatsNotLoaded(onRetry = { scope.launch { live.catchUp() } })
            }

            shown.favorites.isEmpty() && shown.chats.isEmpty() -> {
                NoChats()
            }

            else -> {
                LazyColumn(modifier = Modifier.fillMaxSize().testTag("chat-rows")) {
                    if (shown.favorites.isNotEmpty()) {
                        section(R.string.chats_favorites, shown.favorites, "favorite-row", onOpen)
                    }
                    section(R.string.chats_chats, shown.chats, "chat-row", onOpen)
                }
            }
        }
    }
}

/** Counts the unread chats of [live] with each change, for the rail's badge of an account that does not show. */
@Composable
fun CountUnread(live: LiveAccount) {
    val context = LocalContext.current
    LaunchedEffect(live, live.revision) {
        try {
            live.unreadChats =
                live.source
                    .chats(deviceClock(context))
                    .unreadChats
                    .toLong()
        } catch (_: MobileException) {
            // the engine stopped: the count stays until the run ends
        }
    }
}

private fun LazyListScope.section(
    title: Int,
    rows: List<ChatRow>,
    tag: String,
    onOpen: (String) -> Unit,
) {
    item(key = "section-$tag") { SectionTitle(title) }
    itemsIndexed(rows, key = { _, row -> "$tag-${row.id}" }) { index, row ->
        ChatRowItem(row, onOpen, Modifier.testTag("$tag-$index"))
    }
}

@Composable
private fun SectionTitle(
    title: Int,
    modifier: Modifier = Modifier,
) {
    Text(
        text = stringResource(title),
        style = MaterialTheme.typography.labelMedium,
        fontWeight = FontWeight.SemiBold,
        color = LocalTeamsPalette.current.mutedForeground,
        modifier = modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 4.dp),
    )
}

/** One row: its avatar and presence, name and time over its preview and unread count; a muted row shows no count. */
@Composable
fun ChatRowItem(
    row: ChatRow,
    onOpen: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val unread = row.unread > 0u
    val muted = LocalTeamsPalette.current.mutedForeground
    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .clickable(role = Role.Button, onClick = { onOpen(row.id) })
                .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Avatar(row.faces, RowAvatar, kind = row.kind, presence = row.presence, muted = row.muted)
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = row.name,
                    style = MaterialTheme.typography.bodyLarge,
                    fontWeight = if (unread) FontWeight.Bold else FontWeight.Normal,
                    color = MaterialTheme.colorScheme.onBackground,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).testTag("chat-name"),
                )
                Text(text = row.time, style = MaterialTheme.typography.labelSmall, color = muted)
            }
            if (row.preview.isNotEmpty() || unread) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = row.preview,
                        style = MaterialTheme.typography.bodyMedium,
                        color = muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).testTag("chat-preview"),
                    )
                    if (unread && !row.muted) UnreadCount(row.unread.toLong(), Modifier.testTag("chat-unread"))
                }
            }
        }
    }
}

/** An unread count on the brand colour, as a list row shows it. */
@Composable
fun UnreadCount(
    count: Long,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier =
            modifier
                .defaultMinSize(minWidth = 20.dp, minHeight = 20.dp)
                .clip(CircleShape)
                .background(MaterialTheme.colorScheme.primary)
                .padding(horizontal = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = countText(count),
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onPrimary,
        )
    }
}

/** A count as a badge shows it: "99+" past 99. */
fun countText(count: Long): String = if (count > MAX_COUNT) "$MAX_COUNT+" else count.toString()

private const val MAX_COUNT = 99L

/** The list with no chat: an icon in a tinted circle, a title and what to expect. */
@Composable
private fun NoChats(modifier: Modifier = Modifier) {
    EmptyList(R.string.chats_none_title, R.string.chats_none, modifier.testTag("chat-list-empty"))
}

/** The list with no chat because the chat service did not answer: why, and "Try again". */
@Composable
private fun ChatsNotLoaded(
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    EmptyList(R.string.chats_failed_title, R.string.chats_failed, modifier.testTag("chat-list-failed")) {
        OutlinedButton(onClick = onRetry, modifier = Modifier.testTag("chat-list-retry")) {
            Text(stringResource(R.string.chats_try_again))
        }
    }
}

/** An icon in a tinted circle, [title], [text] and [action], in the middle of the list. */
@Composable
private fun EmptyList(
    @StringRes title: Int,
    @StringRes text: Int,
    modifier: Modifier = Modifier,
    action: @Composable () -> Unit = {},
) {
    Column(
        modifier = modifier.fillMaxSize().padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
    ) {
        Box(
            modifier = Modifier.size(56.dp).clip(CircleShape).background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Glyphs.MessagesSquare,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(28.dp),
            )
        }
        Text(
            text = stringResource(title),
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onBackground,
        )
        Text(
            text = stringResource(text),
            style = MaterialTheme.typography.bodyMedium,
            color = LocalTeamsPalette.current.mutedForeground,
            textAlign = TextAlign.Center,
        )
        action()
    }
}
