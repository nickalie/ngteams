package com.nickalie.ngteams.ui.teams

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.ChannelHeader
import com.nickalie.ngteams.core.ffi.ChannelKind
import com.nickalie.ngteams.core.ffi.MessageRow
import com.nickalie.ngteams.core.ffi.Replies
import com.nickalie.ngteams.ui.chats.Avatar
import com.nickalie.ngteams.ui.chats.HeaderHeight
import com.nickalie.ngteams.ui.chats.Loaded
import com.nickalie.ngteams.ui.chats.MessageBlocks
import com.nickalie.ngteams.ui.chats.MessageTaps
import com.nickalie.ngteams.ui.chats.NoteLine
import com.nickalie.ngteams.ui.chats.Pictures
import com.nickalie.ngteams.ui.chats.ReactionChips
import com.nickalie.ngteams.ui.chats.SenderFace
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

/** How far a team face's initials are of its side, as on the desktop. */
private const val INITIALS_SHARE = 0.36f

/** How round a team face's corners are, of its side. */
private const val CORNER_SHARE = 0.2f

/** How far a replier's face runs under the one before it. */
private val FaceOverlap = 6.dp

/**
 * A team's face: its picture once [pictures] read it, its [initials] on its [colour] (`0xRRGGBB`) until then; a
 * rounded square, as the desktop's list draws it.
 */
@Composable
fun TeamFace(
    team: String,
    initials: String,
    colour: UInt,
    size: Dp,
    pictures: Pictures?,
    modifier: Modifier = Modifier,
    picture: Boolean = true,
) {
    var bitmap: ImageBitmap? by remember(team) { mutableStateOf(pictures?.kept(team)) }
    LaunchedEffect(team, pictures, picture) {
        if (bitmap != null || pictures == null || !picture) return@LaunchedEffect
        (pictures.load(team) as? Loaded.Shown)?.let { bitmap = it.bitmap }
    }
    val shape = RoundedCornerShape(size * CORNER_SHARE)
    val shown = bitmap
    if (shown != null) {
        Image(
            bitmap = shown,
            contentDescription = null,
            contentScale = ContentScale.Crop,
            modifier = modifier.size(size).clip(shape).testTag("team-picture"),
        )
        return
    }
    Box(
        modifier =
            modifier
                .size(size)
                .clip(shape)
                .background(Color(0xFF000000.toInt() or colour.toInt()))
                .testTag("team-initials"),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = initials,
            color = Color.White,
            fontWeight = FontWeight.SemiBold,
            fontSize = (size.value * INITIALS_SHARE).sp,
        )
    }
}

/** The top of a channel's view or of a post's thread: "Back", the team's face, [title], and the team's name. */
@Composable
internal fun ChannelTop(
    title: String,
    channel: ChannelHeader,
    pictures: Pictures,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val muted = LocalTeamsPalette.current.mutedForeground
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
        TeamFace(channel.team, channel.teamInitials, channel.teamColour, SenderFace, pictures)
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.onBackground,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false).testTag("chat-title"),
                )
                ChannelMark(channel.kind)
            }
            val under = if (channel.post != null) channel.name else channel.teamName
            Text(
                text = under,
                style = MaterialTheme.typography.labelSmall,
                color = muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.testTag("chat-subtitle"),
            )
        }
    }
}

/** What a channel's kind shows by its name: Teams' lock for a private one, the people of a shared one. */
@Composable
internal fun ChannelMark(
    kind: ChannelKind,
    modifier: Modifier = Modifier,
) {
    val glyph =
        when (kind) {
            ChannelKind.STANDARD -> return
            ChannelKind.PRIVATE -> Glyphs.Lock
            ChannelKind.SHARED -> Glyphs.UsersRound
        }
    val words = if (kind == ChannelKind.PRIVATE) R.string.channel_private else R.string.channel_shared
    Icon(
        imageVector = glyph,
        contentDescription = stringResource(words),
        tint = LocalTeamsPalette.current.mutedForeground,
        modifier = modifier.size(14.dp).testTag("channel-${kind.name.lowercase()}"),
    )
}

/**
 * A channel's post as a card, as Teams' channel draws one: its sender's face, name and time, its text, its reactions
 * and where the account's write on it stands; when [replyable], its replies summed up and "Reply", either of which
 * opens its thread ([MessageTaps.thread]). A long press opens its actions.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun Post(
    message: MessageRow,
    pictures: Pictures,
    taps: MessageTaps,
    replyable: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    val shape = RoundedCornerShape(8.dp)
    Column(
        modifier =
            modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 6.dp)
                .clip(shape)
                .background(colors.surface)
                .then(if (palette.depth) Modifier else Modifier.border(1.dp, colors.outline, shape))
                .combinedClickable(onClick = {}, onLongClick = { taps.open(message) })
                .testTag("post"),
    ) {
        Row(modifier = Modifier.padding(start = 12.dp, end = 12.dp, top = 10.dp)) {
            Avatar(listOf(message.face), SenderFace)
            Spacer(Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                PostHeader(message)
                MessageBlocks(
                    blocks = message.blocks,
                    pictures = pictures,
                    modifier = Modifier.padding(top = 2.dp, bottom = 8.dp).testTag("message-body"),
                )
                ReactionChips(message, onReact = { key -> taps.react(message, key) })
                message.note?.let { NoteLine(it, onSendAgain = taps::sendAgain) }
            }
        }
        if (!replyable) {
            Spacer(Modifier.height(4.dp))
            return@Column
        }
        message.replies?.let { RepliesLine(message.id, it, onOpen = { taps.thread(message) }) }
        HorizontalDivider(color = colors.outline)
        ReplyLink(message, onReply = { taps.thread(message) })
    }
}

/** A post's header: its sender's name, the time and "Edited". */
@Composable
private fun PostHeader(message: MessageRow) {
    val muted = LocalTeamsPalette.current.mutedForeground
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            text = message.sender,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false).testTag("message-sender"),
        )
        Text(text = message.time, style = MaterialTheme.typography.labelMedium, color = muted)
        if (message.edited) {
            Text(
                text = stringResource(R.string.chat_edited),
                style = MaterialTheme.typography.labelMedium,
                color = muted,
                modifier = Modifier.testTag("message-edited"),
            )
        }
    }
}

/** A post's replies summed up, as the desktop draws them: the repliers' faces, "N replies", when the last came. */
@Composable
private fun RepliesLine(
    post: String,
    replies: Replies,
    onOpen: () -> Unit,
) {
    val palette = LocalTeamsPalette.current
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable(onClick = onOpen)
                .padding(start = 52.dp, end = 12.dp, top = 2.dp, bottom = 8.dp)
                .testTag("replies-$post"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row {
            replies.faces.forEachIndexed { at, face ->
                Avatar(
                    listOf(face),
                    20.dp,
                    modifier =
                        Modifier
                            .offset(x = -FaceOverlap * at)
                            .border(1.dp, MaterialTheme.colorScheme.surface, CircleShape),
                )
            }
        }
        Text(
            text = replies.label,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.offset(x = -FaceOverlap * (replies.faces.size - 1).coerceAtLeast(0)),
        )
        Text(
            text = replies.last,
            style = MaterialTheme.typography.labelSmall,
            color = palette.mutedForeground,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** A post's "Reply": its thread, where the reply goes. */
@Composable
private fun ReplyLink(
    message: MessageRow,
    onReply: () -> Unit,
) {
    val enabled = message.actions.reply && !message.pending
    val tint = if (enabled) MaterialTheme.colorScheme.primary else LocalTeamsPalette.current.mutedForeground
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable(enabled = enabled, onClick = onReply)
                .padding(horizontal = 12.dp, vertical = 10.dp)
                .testTag("post-reply"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(Glyphs.Reply, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
        Text(text = stringResource(R.string.post_reply), style = MaterialTheme.typography.labelLarge, color = tint)
    }
}
