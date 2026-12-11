package com.nickalie.ngteams.ui.compose

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.LineKind
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.mentionQuery
import com.nickalie.ngteams.ui.chats.Avatar
import com.nickalie.ngteams.ui.chats.ReactionPicker
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** How many lines the box grows to before it scrolls, as the desktop's. */
private const val MAX_LINES = 8

/** How long the box rests after a change before it asks who the mention picker offers. */
private const val MENTION_PAUSE_MS = 150L

/** What the box asks of its chat: who a mention can name, the send, and the typing signal. */
interface ComposerActions {
    /** Who the mention picker offers for [query]; none where nobody can be mentioned. */
    suspend fun candidates(query: String): List<Candidate>

    /** Sends [draft] as [mode] says; what went wrong, or null when it went to the outbox. */
    suspend fun send(
        draft: Draft,
        mode: Mode,
    ): String?

    /** The account types: the facade sends it at most once in a while, and only when the user lets it. */
    suspend fun typing()

    /**
     * The send waits for more than the outbox before its write is queued (a new chat is made first): the box keeps the
     * draft and takes nothing more until it ends.
     */
    val waitsForSend: Boolean get() = false
}

/** The text of a facade error as the box shows it. */
fun MobileException.shown(): String =
    when (this) {
        is MobileException.Refused -> reason
        is MobileException.Stopped -> "The account stopped."
        is MobileException.SignedOut -> "Sign in again to send."
        is MobileException.NotFound -> "The message is gone."
        is MobileException.Failed -> "Something went wrong ($kind)."
    }

/**
 * The compose box under a chat's messages, as the desktop's: a rounded box with "Type a message" (or [placeholder]: a
 * channel's "Message in <channel>", a thread's "Reply in thread"), Format (the format
 * bar over the box: Bold, Italic, Underline, Strikethrough, the bulleted and numbered lists, Quote, Insert link and
 * Code), Emoji (the emoji picker) and Send, the brand line along its foot while it has the focus. A reply or an edit
 * shows its bar over the box with a close mark. An `@` that starts a word opens the mention picker over the box: a tap
 * puts that person in as a mention. A send empties the box at once; what went wrong with it shows over the box, and the
 * box gets its text back when it is still empty and not replying or editing. A send that
 * [ComposerActions.waitsForSend] keeps the box as it is until the send ends.
 */
@Composable
fun Composer(
    state: ComposerState,
    actions: ComposerActions,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
) {
    val scope = rememberCoroutineScope()
    var offered by remember { mutableStateOf<List<Candidate>>(emptyList()) }
    LaunchedEffect(state.value) {
        delay(MENTION_PAUSE_MS)
        val query =
            mentionQuery(
                state.draft(),
                state.value.selection.start
                    .toUInt(),
            )
        offered =
            query?.let {
                try {
                    actions.candidates(it.query)
                } catch (_: MobileException) {
                    emptyList()
                }
            } ?: emptyList()
    }
    // a kept draft that shows again is not typing
    var typed by remember(state) { mutableStateOf(state.value.text) }
    LaunchedEffect(state.value.text) {
        if (state.value.text == typed) return@LaunchedEffect
        typed = state.value.text
        if (state.value.text.isNotBlank() && state.mode !is Mode.Edit) {
            try {
                actions.typing()
            } catch (_: MobileException) {
                // typing is a hint: a signal that fails is dropped
            }
        }
    }
    val send: () -> Unit = {
        val (draft, mode) = state.take(hold = actions.waitsForSend)
        scope.launch { state.end(draft, mode, actions.send(draft, mode)) }
    }
    Column(modifier = modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp).testTag("composer")) {
        state.problem?.let {
            Text(
                text = it,
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(bottom = 4.dp).testTag("composer-problem"),
            )
        }
        offered.takeIf { it.isNotEmpty() }?.let { found ->
            MentionPicker(found, onPick = { candidate ->
                state.mention(candidate)
                offered = emptyList()
            })
        }
        ModeBar(state)
        Box(modifier = Modifier.fillMaxWidth()) {
            ComposeBox(state, onSend = send, placeholder = placeholder)
        }
    }
}

/** The bar of a reply or an edit over the box, with its close mark. */
@Composable
private fun ModeBar(state: ComposerState) {
    val mode = state.mode
    if (mode is Mode.New) return
    val palette = LocalTeamsPalette.current
    val colors = MaterialTheme.colorScheme
    val (title, detail, close) =
        when (mode) {
            is Mode.Reply -> {
                Triple(
                    stringResource(R.string.compose_replying, mode.replying.sender),
                    mode.replying.preview,
                    stringResource(R.string.compose_cancel_reply),
                )
            }

            else -> {
                Triple(stringResource(R.string.compose_editing), "", stringResource(R.string.compose_cancel_edit))
            }
        }
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .padding(bottom = 6.dp)
                .clip(RoundedCornerShape(6.dp))
                .background(colors.surface)
                .drawBehind { drawRect(colors.primary, size = size.copy(width = 3.dp.toPx())) }
                .padding(start = 12.dp, top = 6.dp, bottom = 6.dp)
                .testTag(if (mode is Mode.Reply) "composer-replying" else "composer-editing"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = colors.onSurface,
            )
            if (detail.isNotEmpty()) {
                Text(
                    text = detail,
                    style = MaterialTheme.typography.labelMedium,
                    color = palette.mutedForeground,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        IconButton(
            onClick = {
                if (mode is Mode.Edit) state.clear() else state.mode = Mode.New
            },
            modifier = Modifier.testTag("composer-mode-close"),
        ) {
            Icon(Glyphs.X, close, tint = palette.mutedForeground, modifier = Modifier.size(18.dp))
        }
    }
}

/** The people the mention picker offers, over the box. */
@Composable
private fun MentionPicker(
    found: List<Candidate>,
    onPick: (Candidate) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    Column(
        modifier =
            Modifier
                .fillMaxWidth()
                .padding(bottom = 6.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(colors.surface)
                .border(1.dp, colors.outline, RoundedCornerShape(8.dp))
                .testTag("mention-picker"),
    ) {
        found.forEachIndexed { index, candidate ->
            Row(
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .clickable { onPick(candidate) }
                        .padding(horizontal = 12.dp, vertical = 8.dp)
                        .testTag("mention-candidate-$index"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Avatar(listOf(candidate.face), 28.dp, presence = candidate.presence)
                Column {
                    Text(text = candidate.name, style = MaterialTheme.typography.bodyMedium, color = colors.onSurface)
                    candidate.detail?.let {
                        Text(text = it, style = MaterialTheme.typography.labelSmall, color = palette.mutedForeground)
                    }
                }
            }
        }
    }
}

/**
 * The box itself: Format, the text, Emoji, Send; the format bar over it while Format is on. An emoji picked goes in
 * at the cursor, in place of the selection, as if typed.
 */
@Composable
private fun ComposeBox(
    state: ComposerState,
    onSend: () -> Unit,
    placeholder: String?,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    val focus = remember { MutableInteractionSource() }
    val focused by focus.collectIsFocusedAsState()
    val shape = RoundedCornerShape(8.dp)
    var linking by remember { mutableStateOf(false) }
    var picking by remember { mutableStateOf(false) }
    Column(
        modifier =
            Modifier
                .fillMaxWidth()
                .clip(shape)
                .background(colors.surface)
                .border(1.dp, colors.outline, shape)
                .drawBehind {
                    if (focused) {
                        val y = size.height - 1.dp.toPx()
                        drawLine(colors.primary, Offset(0f, y), Offset(size.width, y), strokeWidth = 2.dp.toPx())
                    }
                },
    ) {
        if (state.formatting) {
            FormatBar(state, onLink = { linking = true })
            HorizontalDivider(color = colors.outline)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconToggleButton(
                checked = state.formatting,
                onCheckedChange = { state.formatting = it },
                modifier = Modifier.testTag("composer-format"),
            ) {
                Icon(
                    imageVector = Glyphs.Format,
                    contentDescription = stringResource(R.string.compose_format),
                    tint = if (state.formatting) colors.primary else palette.mutedForeground,
                    modifier = Modifier.size(20.dp),
                )
            }
            ComposeField(state, focus, placeholder, Modifier.weight(1f))
            EmojiAndSend(state, onEmoji = { picking = true }, onSend = onSend)
        }
    }
    if (linking) LinkDialog(state, onDismiss = { linking = false })
    if (picking) {
        ReactionPicker(
            marked = emptySet(),
            onPick = { choice ->
                picking = false
                state.insert(choice.glyph)
            },
            onDismiss = { picking = false },
            title = stringResource(R.string.compose_emoji),
            tag = "emoji-picker",
        )
    }
}

/** Emoji and Send, at the end of the box. */
@Composable
private fun EmojiAndSend(
    state: ComposerState,
    onEmoji: () -> Unit,
    onSend: () -> Unit,
) {
    val palette = LocalTeamsPalette.current
    Row(verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = onEmoji, enabled = !state.held, modifier = Modifier.testTag("composer-emoji")) {
            Icon(
                imageVector = Glyphs.Emoji,
                contentDescription = stringResource(R.string.compose_emoji),
                tint = palette.mutedForeground,
                modifier = Modifier.size(20.dp),
            )
        }
        IconButton(onClick = onSend, enabled = state.canSend, modifier = Modifier.testTag("composer-send")) {
            Icon(
                imageVector = Glyphs.Send,
                contentDescription = stringResource(R.string.compose_send),
                tint = if (state.canSend) MaterialTheme.colorScheme.primary else palette.mutedForeground,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

/**
 * The text of the box, its marks, links and mentions drawn in it, and the placeholder while it is empty and its line
 * draws no list or quote prefix.
 */
@Composable
private fun ComposeField(
    state: ComposerState,
    focus: MutableInteractionSource,
    placeholder: String?,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    BasicTextField(
        value = state.value,
        onValueChange = state::change,
        readOnly = state.held,
        modifier = modifier.padding(vertical = 10.dp).testTag("composer-text"),
        textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
        cursorBrush = SolidColor(colors.primary),
        maxLines = MAX_LINES,
        interactionSource = focus,
        visualTransformation =
            ComposeStyles(
                colors.primary,
                LocalTeamsPalette.current.mutedForeground,
                state.draft(),
            ),
        decorationBox = { field ->
            Box {
                if (state.value.text.isEmpty() && state.kinds.kindAt(0) == LineKind.PARAGRAPH) {
                    Text(
                        text = placeholder ?: stringResource(R.string.compose_placeholder),
                        style = MaterialTheme.typography.bodyLarge,
                        color = LocalTeamsPalette.current.mutedForeground,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                field()
            }
        },
    )
}
