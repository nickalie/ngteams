package com.nickalie.ngteams.ui.compose

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.LinkRange
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.MarkRange
import com.nickalie.ngteams.core.ffi.MentionRange
import com.nickalie.ngteams.core.ffi.Replying
import com.nickalie.ngteams.core.ffi.mentionQuery

/** What the box writes: a new message, a reply, or an edit of the account's message. */
sealed interface Mode {
    data object New : Mode

    data class Reply(
        val replying: Replying,
    ) : Mode

    data class Edit(
        val messageId: String,
    ) : Mode
}

/** A range of the box's text (UTF-16 units, as the facade's draft counts them). */
private data class Span(
    val start: Int,
    val end: Int,
)

/**
 * What the compose box holds: its text and selection, and the ranges of its marks, mentions and links, as the
 * facade's [Draft] takes them. An edit of the text moves the ranges with it: a mark or a link keeps what is left of it
 * and takes what is typed inside it; a mention is one piece, so a delete that touches it deletes all of it, and a
 * change inside it makes it plain text. Text typed at a collapsed cursor takes the [typingMarks]: the marks of the
 * character before the cursor, or those that the format bar set there.
 */
@Stable
class ComposerState {
    var value by mutableStateOf(TextFieldValue(""))
        private set
    var marks by mutableStateOf(listOf<MarkRange>())
        private set
    var mentions by mutableStateOf(listOf<MentionRange>())
        private set
    var links by mutableStateOf(listOf<LinkRange>())
        private set
    var typingMarks by mutableStateOf(setOf<Mark>())
        private set

    /** The format bar shows. */
    var formatting by mutableStateOf(false)

    var mode: Mode by mutableStateOf(Mode.New)

    /** What went wrong with the last send, until the next change. */
    var problem: String? by mutableStateOf(null)

    /** A send holds the box ([take]): it keeps its draft and takes no change until the send ends. */
    var held by mutableStateOf(false)
        private set

    /** The box holds something to send and waits for no send. */
    val canSend: Boolean get() = !held && value.text.isNotBlank()

    fun draft(): Draft = Draft(value.text, marks, mentions, links)

    /** Takes a change of the text field. */
    fun change(next: TextFieldValue) {
        val old = value.text
        if (next.text == old) {
            if (next.selection != value.selection) typingMarks = marksBefore(next.selection)
            value = next
            return
        }
        problem = null
        val shift = Shift.of(old, next.text, next.selection.max)
        val touched = mentions.firstOrNull { it.span().overlaps(shift.removed) }
        if (shift.inserted == 0 && touched != null) {
            // a mention goes as one piece
            val m = touched.span()
            val start = minOf(m.start, shift.removed.start)
            val end = maxOf(m.end, shift.removed.end)
            mentions = mentions - touched
            change(TextFieldValue(old.removeRange(start, end), TextRange(start)))
            return
        }
        val typed = typingMarks.map { MarkRange(shift.prefix.toUInt(), (shift.prefix + shift.inserted).toUInt(), it) }
        marks = normalized(marks.mapNotNull { shift.mark(it) } + typed)
        mentions = mentions.mapNotNull { shift.mention(it) }
        links = links.mapNotNull { shift.link(it) }
        value = next
    }

    /**
     * Sets [mark] on the selection, or takes it off when all of the selection has it; at a collapsed cursor, on what
     * is typed next.
     */
    fun toggle(mark: Mark) {
        val selection = value.selection
        if (selection.collapsed) {
            typingMarks = if (mark in typingMarks) typingMarks - mark else typingMarks + mark
            return
        }
        val start = selection.min
        val end = selection.max
        val covered = (start until end).all { at -> marks.any { it.mark == mark && it.covers(at) } }
        marks =
            if (covered) {
                normalized(
                    marks.flatMap { range ->
                        if (range.mark != mark) return@flatMap listOf(range)
                        listOf(
                            MarkRange(range.start, minOf(range.end.toInt(), start).toUInt(), mark),
                            MarkRange(maxOf(range.start.toInt(), end).toUInt(), range.end, mark),
                        )
                    },
                )
            } else {
                normalized(marks + MarkRange(start.toUInt(), end.toUInt(), mark))
            }
    }

    /** Whether [mark] shows as on in the format bar: on all of the selection, or for what is typed next. */
    fun isOn(mark: Mark): Boolean {
        val selection = value.selection
        if (selection.collapsed) return mark in typingMarks
        return (selection.min until selection.max).all { at -> marks.any { it.mark == mark && it.covers(at) } }
    }

    /**
     * Puts [candidate] as a mention in place of the `@` typed before the cursor and what follows it, with a space after
     * it. The `@` is read from the text now, which may have changed since the picker was asked; nothing changes when no
     * `@` is there any more.
     */
    fun mention(candidate: Candidate) {
        val at = mentionQuery(draft(), value.selection.start.toUInt())?.at?.toInt() ?: return
        val text = value.text
        val cursor = value.selection.start.coerceIn(at, text.length)
        val replaced = text.substring(0, at) + candidate.name + " " + text.substring(cursor)
        val end = at + candidate.name.length
        change(TextFieldValue(replaced, TextRange(end + 1)))
        mentions = (mentions + MentionRange(at.toUInt(), end.toUInt(), candidate.mri)).sortedBy { it.start }
        // a mention's name carries no marks; the marks around it stay
        marks =
            normalized(
                marks.flatMap { range ->
                    listOf(
                        MarkRange(range.start, minOf(range.end.toInt(), at).toUInt(), range.mark),
                        MarkRange(maxOf(range.start.toInt(), end).toUInt(), range.end, range.mark),
                    )
                },
            )
    }

    /** Loads [draft] into the box, its cursor at the end. */
    fun load(draft: Draft) {
        value = TextFieldValue(draft.text, TextRange(draft.text.length))
        marks = draft.marks
        mentions = draft.mentions
        links = draft.links
        typingMarks = emptySet()
        problem = null
    }

    /**
     * Takes the draft and the mode for a send. The box empties, as the desktop's does when it queues the write; with
     * [hold], the box keeps them and takes no change until the send [end]s.
     */
    fun take(hold: Boolean = false): Pair<Draft, Mode> {
        val taken = draft() to mode
        if (hold) held = true else clear()
        return taken
    }

    /**
     * Ends the send of [draft] as [mode] with its [problem], none when it went. A held box empties when it went and
     * keeps its draft when not. An emptied box gets the draft back only while it is still empty and not replying or
     * editing; text typed since stays.
     */
    fun end(
        draft: Draft,
        mode: Mode,
        problem: String?,
    ) {
        if (held) {
            held = false
            if (problem == null) clear()
        } else if (problem != null && value.text.isEmpty() && this.mode == Mode.New) {
            load(draft)
            this.mode = mode
        }
        problem?.let { this.problem = it }
    }

    /** Empties the box and ends a reply or an edit. */
    fun clear() {
        load(Draft("", emptyList(), emptyList(), emptyList()))
        mode = Mode.New
    }

    private fun marksBefore(selection: TextRange): Set<Mark> {
        if (!selection.collapsed || selection.start == 0) return emptySet()
        val at = selection.start - 1
        return marks.filter { it.covers(at) }.map { it.mark }.toSet()
    }
}

/** A change of the text: [removed] of the old text gave way to [inserted] characters at [prefix]. */
private class Shift(
    val prefix: Int,
    val removed: Span,
    val inserted: Int,
) {
    private val delta = inserted - (removed.end - removed.start)
    private val insertion = removed.start == removed.end

    // a range's start before the change stays, at or after it moves; an end at the change stays with an insertion
    private fun start(at: Int): Int =
        when {
            insertion -> if (at >= prefix) at + delta else at
            at <= removed.start -> at
            at >= removed.end -> at + delta
            else -> removed.start
        }

    private fun end(at: Int): Int =
        when {
            insertion -> if (at > prefix) at + delta else at
            at >= removed.end -> at + delta
            at <= removed.start -> at
            else -> removed.start
        }

    fun mark(range: MarkRange): MarkRange? {
        val start = start(range.start.toInt())
        val end = end(range.end.toInt())
        return if (start < end) MarkRange(start.toUInt(), end.toUInt(), range.mark) else null
    }

    /** A mention that the change touches is gone: only its whole name mentions. */
    fun mention(mention: MentionRange): MentionRange? {
        val span = mention.span()
        val inside = span.overlaps(removed) || (span.start < prefix && prefix < span.end)
        return if (inside) null else MentionRange(start(span.start).toUInt(), end(span.end).toUInt(), mention.mri)
    }

    fun link(link: LinkRange): LinkRange? {
        val start = start(link.start.toInt())
        val end = end(link.end.toInt())
        return if (start < end) LinkRange(start.toUInt(), end.toUInt(), link.href) else null
    }

    companion object {
        /** The change from [old] to [new], which ends at [cursor] of [new]: a typed letter is at the cursor. */
        fun of(
            old: String,
            new: String,
            cursor: Int,
        ): Shift {
            val suffix = commonSuffix(old, new, (new.length - cursor.coerceIn(0, new.length)))
            val prefix = commonPrefix(old, new, minOf(old.length, new.length) - suffix)
            return Shift(prefix, Span(prefix, old.length - suffix), new.length - suffix - prefix)
        }
    }
}

private fun MentionRange.span() = Span(start.toInt(), end.toInt())

private fun Span.overlaps(other: Span) = start < other.end && other.start < end

private fun MarkRange.covers(at: Int) = start.toInt() <= at && at < end.toInt()

private fun commonPrefix(
    a: String,
    b: String,
    most: Int,
): Int {
    var at = 0
    while (at < most && a[at] == b[at]) at++
    return at
}

private fun commonSuffix(
    a: String,
    b: String,
    limit: Int,
): Int {
    val most = minOf(a.length, b.length, limit)
    var at = 0
    while (at < most && a[a.length - 1 - at] == b[b.length - 1 - at]) at++
    return at
}

/** The marks with the ranges of each mark that touch or overlap made one. */
private fun normalized(marks: List<MarkRange>): List<MarkRange> =
    marks
        .filter { it.start < it.end }
        .groupBy { it.mark }
        .flatMap { (mark, ranges) ->
            val merged = mutableListOf<MarkRange>()
            for (range in ranges.sortedBy { it.start }) {
                val last = merged.lastOrNull()
                if (last != null && range.start <= last.end) {
                    merged[merged.size - 1] = MarkRange(last.start, maxOf(last.end, range.end), mark)
                } else {
                    merged += range
                }
            }
            merged
        }.sortedWith(compareBy({ it.start }, { it.mark.ordinal }))
