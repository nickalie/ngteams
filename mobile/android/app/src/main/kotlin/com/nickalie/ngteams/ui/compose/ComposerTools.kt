package com.nickalie.ngteams.ui.compose

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import com.nickalie.ngteams.core.ffi.LineKind
import com.nickalie.ngteams.core.ffi.LinkRange

/**
 * Makes each line of the selection of [kind], or paragraphs when all of them are of it, as the desktop's list and quote
 * tools do.
 */
fun ComposerState.toggle(kind: LineKind) {
    val lines = selectedLines()
    val all = lines.all { kinds.kindAt(it) == kind }
    kinds = withKind(kinds, lines, if (all) LineKind.PARAGRAPH else kind)
}

/** Whether each line of the selection is of [kind]: its tool shows as on. */
fun ComposerState.isOn(kind: LineKind): Boolean = selectedLines().all { kinds.kindAt(it) == kind }

/** Puts [text] in place of the selection, as if typed: an emoji from the picker. */
fun ComposerState.insert(text: String) {
    val selection = value.selection
    val replaced = value.text.replaceRange(selection.min, selection.max, text)
    change(TextFieldValue(replaced, TextRange(selection.min + text.length)))
}

/** The link at the selection's start, if one is there: Link shows it to change or remove. */
fun ComposerState.linkAt(): LinkRange? {
    val at = value.selection.min
    return links.firstOrNull { it.start < it.end && it.start.toInt() <= at && at <= it.end.toInt() }
}

/** The text that Link offers to show: the link's at the cursor, else the selection. */
fun ComposerState.linkText(): String {
    val link = linkAt()?.takeIf { value.selection.collapsed }
    return if (link != null) {
        value.text.substring(link.start.toInt(), link.end.toInt())
    } else {
        value.text.substring(value.selection.min, value.selection.max)
    }
}

/**
 * Makes [shown] a link to [href] in place of the selection (the link at the cursor, when the selection is empty and on
 * one), or at the cursor; with nothing [shown], the selection, or else the address, shows.
 */
fun ComposerState.link(
    shown: String,
    href: String,
) {
    val at = linkAt()?.takeIf { value.selection.collapsed }
    val start = at?.start?.toInt() ?: value.selection.min
    val end = at?.end?.toInt() ?: value.selection.max
    val text = shown.ifBlank { value.text.substring(start, end).ifEmpty { href } }
    change(TextFieldValue(value.text.replaceRange(start, end, text), TextRange(start + text.length)))
    val span = Span(start, start + text.length)
    val kept = links.filterNot { Span(it.start.toInt(), it.end.toInt()).overlaps(span) }
    links = (kept + LinkRange(start.toUInt(), (start + text.length).toUInt(), href)).sortedBy { it.start }
}

/** Takes the link at the selection's start off; its text stays. */
fun ComposerState.unlink() {
    val link = linkAt() ?: return
    links = links - link
}

/** The lines that the selection touches. */
private fun ComposerState.selectedLines(): IntRange =
    lineOf(value.text, value.selection.min)..lineOf(value.text, value.selection.max)

/** The kind of [line]; a line past the end is a paragraph. */
internal fun List<LineKind>.kindAt(line: Int): LineKind = getOrElse(line) { LineKind.PARAGRAPH }
