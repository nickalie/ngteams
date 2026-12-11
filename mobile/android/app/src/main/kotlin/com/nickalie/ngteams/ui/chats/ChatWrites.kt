package com.nickalie.ngteams.ui.chats

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.Again
import com.nickalie.ngteams.core.ffi.Block
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.ChatViewInterface
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.MessageRow
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.SendNote
import com.nickalie.ngteams.ui.compose.ComposerActions
import com.nickalie.ngteams.ui.compose.ComposerState
import com.nickalie.ngteams.ui.compose.Mode
import com.nickalie.ngteams.ui.compose.shown
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * What an open chat writes, each through the facade's [view] (its outbox): the box's send, reply and edit, and a
 * message's reactions, delete and "Send again". It holds which sheet or question shows over the chat. A write that
 * fails says so over the box.
 */
@Stable
internal class ChatWrites(
    private val view: ChatViewInterface,
    private val composer: ComposerState,
    private val scope: CoroutineScope,
    private val context: Context,
    /** In a channel's posts: opens a post's thread, where a reply goes. */
    private val onThread: ((String) -> Unit)? = null,
) : ComposerActions,
    MessageTaps {
    /** The message whose long-press sheet shows. */
    var sheet: MessageRow? by mutableStateOf(null)

    /** The message whose reaction picker shows. */
    var picking: MessageRow? by mutableStateOf(null)

    /** The message whose delete waits for its question. */
    var deleting: MessageRow? by mutableStateOf(null)

    /** The row whose "Send again" waits for its warning. */
    var warning: SendNote? by mutableStateOf(null)

    override suspend fun candidates(query: String): List<Candidate> = view.mentionCandidates(query)

    override suspend fun send(
        draft: Draft,
        mode: Mode,
    ): String? =
        try {
            when (mode) {
                Mode.New -> view.send(draft, null)
                is Mode.Reply -> view.send(draft, mode.replying.messageId)
                is Mode.Edit -> view.edit(mode.messageId, draft)
            }
            null
        } catch (failed: MobileException) {
            failed.shown()
        }

    override suspend fun typing() {
        view.typing()
    }

    override fun open(message: MessageRow) {
        if (!message.pending) sheet = message
    }

    override fun react(
        message: MessageRow,
        key: String,
    ) = write { view.react(message.id, key) }

    override fun thread(message: MessageRow) {
        if (!message.pending) onThread?.invoke(message.id)
    }

    override fun sendAgain(note: SendNote) {
        if (note.again == Again.AFTER_WARNING) {
            warning = note
        } else {
            write { view.resend(note.row) }
        }
    }

    /** The long-press sheet's actions on [message]. */
    fun menu(message: MessageRow): MessageMenu =
        object : MessageMenu {
            override fun react(key: String) {
                sheet = null
                write { view.react(message.id, key) }
            }

            override fun moreReactions() {
                sheet = null
                picking = message
            }

            override fun reply() {
                sheet = null
                val thread = onThread
                if (thread != null) {
                    thread(message.id)
                } else {
                    write { composer.mode = Mode.Reply(view.replying(message.id)) }
                }
            }

            override fun edit() {
                sheet = null
                write {
                    val draft = view.editDraft(message.id)
                    if (draft == null) {
                        composer.problem = context.getString(R.string.compose_cant_edit)
                    } else {
                        composer.load(draft)
                        composer.mode = Mode.Edit(message.id)
                    }
                }
            }

            override fun copy() {
                sheet = null
                val clipboard = context.getSystemService(ClipboardManager::class.java)
                clipboard?.setPrimaryClip(ClipData.newPlainText("message", plainText(message)))
            }

            override fun delete() {
                sheet = null
                deleting = message
            }

            override fun dismiss() {
                sheet = null
            }
        }

    fun pick(key: String) {
        val message = picking ?: return
        picking = null
        write { view.react(message.id, key) }
    }

    fun delete() {
        val message = deleting ?: return
        deleting = null
        write {
            view.delete(message.id)
            val mode = composer.mode
            if (mode is Mode.Edit && mode.messageId == message.id) composer.clear()
        }
    }

    fun sendAgainAnyway() {
        val note = warning ?: return
        warning = null
        write { view.resend(note.row) }
    }

    private fun write(work: suspend () -> Unit) {
        scope.launch {
            try {
                work()
            } catch (failed: MobileException) {
                composer.problem = failed.shown()
            }
        }
    }

    /** The sheet, the picker or the question that shows over the chat. */
    @Composable
    fun Overlays() {
        val quick by produceState(emptyList(), view) { value = view.quickReactions() }
        val reply = if (onThread != null) R.string.message_reply_thread else R.string.message_reply
        sheet?.let { MessageSheet(it, quick, menu(it), reply) }
        picking?.let { message ->
            val mine =
                message.reactions
                    .filter { it.mine }
                    .map { it.key }
                    .toSet()
            ReactionPicker(mine, onPick = { pick(it.key) }, onDismiss = { picking = null })
        }
        deleting?.let { DeleteDialog(onConfirm = ::delete, onDismiss = { deleting = null }) }
        warning?.let { note ->
            SendAgainDialog(note.warning.orEmpty(), onConfirm = ::sendAgainAnyway, onDismiss = { warning = null })
        }
    }
}

@Composable
internal fun rememberChatWrites(
    view: ChatViewInterface,
    composer: ComposerState,
    onThread: ((String) -> Unit)? = null,
): ChatWrites {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val thread = onThread?.let { rememberUpdatedState(it) }
    return remember(view, composer, thread != null) {
        ChatWrites(view, composer, scope, context, thread?.let { state -> { post -> state.value(post) } })
    }
}

/** A message's text as plain text: its lines, each block on its own line. */
internal fun plainText(message: MessageRow): String =
    message.blocks
        .mapNotNull { block ->
            when (block) {
                is Block.Text -> block.spans.joinToString("") { it.text }
                is Block.Code -> block.text
                else -> null
            }
        }.joinToString("\n")
