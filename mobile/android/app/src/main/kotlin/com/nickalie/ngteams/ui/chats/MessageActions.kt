package com.nickalie.ngteams.ui.chats

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.Again
import com.nickalie.ngteams.core.ffi.MessageRow
import com.nickalie.ngteams.core.ffi.ReactionCategory
import com.nickalie.ngteams.core.ffi.ReactionChoice
import com.nickalie.ngteams.core.ffi.SendNote
import com.nickalie.ngteams.core.ffi.reactionCatalog
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

/** The catalog of the facade, read once: it does not change in a run. */
val Catalog: List<ReactionCategory> by lazy { reactionCatalog() }

/** A message's reactions as chips under its bubble: the emoji and the count, the account's own in the brand colour. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ReactionChips(
    message: MessageRow,
    onReact: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (message.reactions.isEmpty()) return
    val colors = MaterialTheme.colorScheme
    FlowRow(
        modifier = modifier.padding(top = 2.dp).testTag("message-reactions"),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for (chip in message.reactions) {
            val shape = RoundedCornerShape(12.dp)
            Row(
                modifier =
                    Modifier
                        .clip(shape)
                        .background(if (chip.mine) colors.primaryContainer else colors.surface)
                        .border(1.dp, if (chip.mine) colors.primary else colors.outline, shape)
                        .then(if (chip.offered) Modifier.clickable { onReact(chip.key) } else Modifier)
                        .padding(horizontal = 8.dp, vertical = 2.dp)
                        .testTag("reaction-${chip.key}"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(text = chip.glyph, fontSize = 14.sp)
                Text(
                    text = chip.count.toString(),
                    style = MaterialTheme.typography.labelMedium,
                    color = if (chip.mine) colors.primary else colors.onSurface,
                )
            }
        }
    }
}

/** Where the account's write on a message stands, and "Send again" when it is offered. */
@Composable
internal fun NoteLine(
    note: SendNote,
    onSendAgain: (SendNote) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier = modifier.padding(top = 2.dp).testTag("message-note"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = note.text,
            style = MaterialTheme.typography.labelSmall,
            color = if (note.problem) colors.error else LocalTeamsPalette.current.mutedForeground,
        )
        if (note.again != Again.NO) {
            Text(
                text = stringResource(R.string.message_send_again),
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                color = colors.primary,
                modifier = Modifier.clickable { onSendAgain(note) }.padding(4.dp).testTag("message-send-again"),
            )
        }
    }
}

/** What the long press on a message does. */
interface MessageMenu {
    fun react(key: String)

    fun moreReactions()

    fun reply()

    fun edit()

    fun copy()

    fun delete()

    fun dismiss()
}

/**
 * The long press's sheet: the quick reactions and "More reactions" on top, then the actions that apply to [message]:
 * Reply (a channel post's "Reply in thread"), Edit, Copy text, Delete (in red).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MessageSheet(
    message: MessageRow,
    quick: List<ReactionChoice>,
    menu: MessageMenu,
    replyWords: Int = R.string.message_reply,
) {
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val colors = MaterialTheme.colorScheme
    ModalBottomSheet(
        onDismissRequest = menu::dismiss,
        sheetState = sheet,
        containerColor = colors.surface,
        modifier = Modifier.testTag("message-sheet"),
    ) {
        if (message.actions.react) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val mine =
                    message.reactions
                        .filter { it.mine }
                        .map { it.key }
                        .toSet()
                for (choice in quick) {
                    ReactionCell(choice, marked = choice.key in mine, onPick = { menu.react(choice.key) })
                }
                Box(
                    modifier =
                        Modifier
                            .size(44.dp)
                            .clip(CircleShape)
                            .background(colors.background)
                            .clickable(onClick = menu::moreReactions)
                            .semantics { contentDescription = "more" }
                            .testTag("sheet-more-reactions"),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Glyphs.SmilePlus,
                        contentDescription = stringResource(R.string.message_more_reactions),
                        tint = colors.onSurface,
                        modifier = Modifier.size(22.dp),
                    )
                }
            }
            HorizontalDivider(color = colors.outline)
        }
        val actions = message.actions
        if (actions.reply) SheetAction(Glyphs.Reply, replyWords, "sheet-reply", onClick = menu::reply)
        if (actions.edit) SheetAction(Glyphs.Pencil, R.string.message_edit, "sheet-edit", onClick = menu::edit)
        if (!message.pending) SheetAction(Glyphs.Copy, R.string.message_copy, "sheet-copy", onClick = menu::copy)
        if (actions.delete) {
            SheetAction(Glyphs.Trash, R.string.message_delete, "sheet-delete", danger = true, onClick = menu::delete)
        }
        Box(Modifier.height(16.dp))
    }
}

@Composable
private fun SheetAction(
    glyph: ImageVector,
    words: Int,
    tag: String,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val color = if (danger) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable(onClick = onClick)
                .padding(horizontal = 20.dp, vertical = 14.dp)
                .testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Icon(glyph, contentDescription = null, tint = color, modifier = Modifier.size(20.dp))
        Text(text = stringResource(words), style = MaterialTheme.typography.bodyLarge, color = color)
    }
}

/** One reaction to pick: its emoji in a round cell, ringed when the account set it already. */
@Composable
private fun ReactionCell(
    choice: ReactionChoice,
    marked: Boolean,
    onPick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Box(
        modifier =
            Modifier
                .size(44.dp)
                .clip(CircleShape)
                .background(if (marked) colors.primaryContainer else colors.background)
                .then(if (marked) Modifier.border(1.dp, colors.primary, CircleShape) else Modifier)
                .clickable(onClick = onPick)
                .semantics { contentDescription = choice.description }
                .testTag("pick-${choice.key}"),
        contentAlignment = Alignment.Center,
    ) {
        Text(text = choice.glyph, fontSize = 22.sp)
    }
}

/**
 * Every reaction Teams offers, in its categories under their titles, as the desktop's picker: a reaction that the
 * account set on the message is ringed, and picking it takes it back. The box's Emoji opens it as its emoji picker
 * ([title], [tag]), as the desktop's Emoji embeds its reaction picker.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
internal fun ReactionPicker(
    marked: Set<String>,
    onPick: (ReactionChoice) -> Unit,
    onDismiss: () -> Unit,
    title: String = stringResource(R.string.reactions_title),
    tag: String = "reaction-picker",
) {
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val colors = MaterialTheme.colorScheme
    val categories = remember { Catalog }
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheet,
        containerColor = colors.surface,
        modifier = Modifier.testTag(tag),
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = colors.onSurface,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        LazyVerticalGrid(
            columns = GridCells.Adaptive(48.dp),
            modifier =
                Modifier
                    .fillMaxWidth()
                    .heightIn(max = 420.dp)
                    .padding(horizontal = 8.dp)
                    .testTag("reaction-grid"),
        ) {
            for (category in categories) {
                item(span = { GridItemSpan(maxLineSpan) }, key = "title-${category.title}") {
                    Text(
                        text = category.title,
                        style = MaterialTheme.typography.labelMedium,
                        color = LocalTeamsPalette.current.mutedForeground,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 8.dp),
                    )
                }
                items(category.reactions, key = { "${category.title}-${it.key}" }) { choice ->
                    Box(modifier = Modifier.padding(2.dp), contentAlignment = Alignment.Center) {
                        ReactionCell(choice, marked = choice.key in marked, onPick = { onPick(choice) })
                    }
                }
            }
        }
    }
}

/** The question before a delete, as the desktop's: "Delete this message?", Delete or Cancel. */
@Composable
internal fun DeleteDialog(
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        text = { Text(stringResource(R.string.message_confirm_delete)) },
        confirmButton = {
            TextButton(onClick = onConfirm, modifier = Modifier.testTag("delete-confirm")) {
                Text(stringResource(R.string.message_delete), color = MaterialTheme.colorScheme.error)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, modifier = Modifier.testTag("delete-cancel")) {
                Text(stringResource(R.string.message_cancel))
            }
        },
        containerColor = MaterialTheme.colorScheme.surface,
        modifier = Modifier.testTag("delete-dialog"),
    )
}

/** The warning before "Send again" of a write that may have arrived or may undo a later change. */
@Composable
internal fun SendAgainDialog(
    warning: String,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        text = { Text(warning) },
        confirmButton = {
            TextButton(onClick = onConfirm, modifier = Modifier.testTag("send-again-confirm")) {
                Text(stringResource(R.string.message_send_again))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.message_cancel)) }
        },
        containerColor = MaterialTheme.colorScheme.surface,
        modifier = Modifier.testTag("send-again-dialog"),
    )
}
