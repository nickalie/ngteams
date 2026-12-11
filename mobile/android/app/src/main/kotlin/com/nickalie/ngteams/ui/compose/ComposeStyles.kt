package com.nickalie.ngteams.ui.compose

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.LineKind
import com.nickalie.ngteams.core.ffi.Mark

/**
 * How the box draws [draft]'s text, read when the box is drawn, so a change of a format draws it again: a bullet or
 * the number before each list item, a bar before each quote line in the muted colour, and the marks, mentions and links
 * over the text.
 */
internal data class ComposeStyles(
    private val brand: Color,
    private val muted: Color,
    private val draft: Draft,
) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val lines = Lines.of(text.text, draft.kinds)
        val styled =
            AnnotatedString.Builder().apply {
                lines.starts.forEachIndexed { line, start ->
                    val end = lines.starts.getOrNull(line + 1)?.let { it - 1 } ?: text.length
                    withStyle(SpanStyle(color = muted)) { append(lines.prefixes[line]) }
                    append(text.text.substring(start, end))
                    if (end < text.length) append('\n')
                }
                for (range in draft.marks) span(lines, range.start, range.end, style(range.mark))
                val linked = SpanStyle(color = brand, textDecoration = TextDecoration.Underline)
                for (link in draft.links) span(lines, link.start, link.end, linked)
                val mentioned = SpanStyle(color = brand, fontWeight = FontWeight.SemiBold)
                for (mention in draft.mentions) span(lines, mention.start, mention.end, mentioned)
                lines.starts.forEachIndexed { line, start ->
                    if (draft.kinds.getOrNull(line) == LineKind.QUOTE) {
                        val end = lines.starts.getOrNull(line + 1)?.let { it - 1 } ?: text.length
                        span(lines, start.toUInt(), end.toUInt(), SpanStyle(color = muted))
                    }
                }
            }
        return TransformedText(styled.toAnnotatedString(), lines)
    }

    private fun AnnotatedString.Builder.span(
        lines: Lines,
        start: UInt,
        end: UInt,
        style: SpanStyle,
    ) {
        val from = lines.originalToTransformed(start.toInt())
        val to = lines.endOf(end.toInt())
        if (from < to) addStyle(style, from, to)
    }

    private fun style(mark: Mark): SpanStyle =
        when (mark) {
            Mark.BOLD -> SpanStyle(fontWeight = FontWeight.Bold)
            Mark.ITALIC -> SpanStyle(fontStyle = FontStyle.Italic)
            Mark.UNDERLINE -> SpanStyle(textDecoration = TextDecoration.Underline)
            Mark.STRIKE -> SpanStyle(textDecoration = TextDecoration.LineThrough)
            Mark.CODE -> SpanStyle(fontFamily = FontFamily.Monospace)
        }
}

/**
 * The lines of the box's text: where each starts, and what shows before it (a bullet, the item's number, a quote's
 * bar). An offset at a line's start maps after its prefix, so the cursor never goes inside one.
 */
internal class Lines private constructor(
    val starts: List<Int>,
    val prefixes: List<String>,
    private val length: Int,
) : OffsetMapping {
    private val before = prefixes.runningFold(0) { sum, prefix -> sum + prefix.length }

    override fun originalToTransformed(offset: Int): Int {
        val at = offset.coerceIn(0, length)
        val line = starts.indexOfLast { it <= at }.coerceAtLeast(0)
        return at + before[line + 1]
    }

    /** Where the end [offset] of a range maps: a range that ends at a line's start leaves out its prefix. */
    fun endOf(offset: Int): Int {
        val at = offset.coerceIn(0, length)
        val line = starts.indexOfLast { it < at }.coerceAtLeast(0)
        return at + before[line + 1]
    }

    override fun transformedToOriginal(offset: Int): Int {
        val line = starts.indices.lastOrNull { starts[it] + before[it] <= offset } ?: 0
        val inLine = offset - starts[line] - before[line] - prefixes[line].length
        return (starts[line] + inLine.coerceAtLeast(0)).coerceAtMost(length)
    }

    companion object {
        fun of(
            text: String,
            kinds: List<LineKind>,
        ): Lines {
            val starts = listOf(0) + text.indices.filter { text[it] == '\n' }.map { it + 1 }
            var number = 0
            val prefixes =
                starts.indices.map { line ->
                    val kind = kinds.getOrElse(line) { LineKind.PARAGRAPH }
                    number = if (kind == LineKind.NUMBERED) number + 1 else 0
                    when (kind) {
                        LineKind.PARAGRAPH -> ""
                        LineKind.BULLET -> "\u2022 "
                        LineKind.NUMBERED -> "$number. "
                        LineKind.QUOTE -> "\u2503 "
                    }
                }
            return Lines(starts, prefixes, text.length)
        }
    }
}
