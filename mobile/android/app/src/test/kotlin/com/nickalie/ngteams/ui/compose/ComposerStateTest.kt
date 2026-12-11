package com.nickalie.ngteams.ui.compose

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.LineKind
import com.nickalie.ngteams.core.ffi.LinkRange
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.MarkRange
import com.nickalie.ngteams.core.ffi.MentionRange
import com.nickalie.ngteams.core.ffi.MentionTarget
import com.nickalie.ngteams.core.ffi.Presence
import com.nickalie.ngteams.ui.face
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The box's text, marks and mentions follow each change of the field. */
class ComposerStateTest {
    private val sam =
        Candidate("8:orgid:sam", "Sam Example", null, face("Sam Example"), Presence.AVAILABLE, MentionTarget.PERSON)

    private fun ComposerState.type(text: String) {
        val at = value.selection.start
        val next = value.text.substring(0, at) + text + value.text.substring(at)
        change(TextFieldValue(next, TextRange(at + text.length)))
    }

    @Test
    fun aMarkOnTheCursorCoversWhatIsTypedUntilItGoesOff() {
        val state = ComposerState()
        state.toggle(Mark.BOLD)
        assertTrue(state.isOn(Mark.BOLD))
        state.type("Bold")
        state.toggle(Mark.BOLD)
        state.type(" @Sa")
        assertEquals(listOf(MarkRange(0u, 4u, Mark.BOLD)), state.marks)
        state.mention(sam)
        assertEquals("Bold Sam Example ", state.value.text)
        assertEquals(listOf(MarkRange(0u, 4u, Mark.BOLD)), state.marks)
        assertEquals(listOf(MentionRange(5u, 16u, "8:orgid:sam", MentionTarget.PERSON)), state.mentions)
    }

    @Test
    fun aDeleteInAMentionTakesTheWholeMention() {
        val state = ComposerState()
        state.type("Hi @S")
        state.mention(sam)
        val text = state.value.text
        state.change(TextFieldValue(text.removeRange(8, 9), TextRange(8)))
        assertEquals("Hi  ", state.value.text)
        assertTrue(state.mentions.isEmpty())
    }

    @Test
    fun aMarkOnASelectionGoesOnAndOff() {
        val state = ComposerState()
        state.type("one two")
        state.change(TextFieldValue("one two", TextRange(4, 7)))
        state.toggle(Mark.ITALIC)
        assertEquals(listOf(MarkRange(4u, 7u, Mark.ITALIC)), state.marks)
        assertTrue(state.isOn(Mark.ITALIC))
        state.toggle(Mark.ITALIC)
        assertTrue(state.marks.isEmpty())
        assertFalse(state.isOn(Mark.ITALIC))
    }

    @Test
    fun textBeforeAMarkMovesIt() {
        val state = ComposerState()
        state.type("ab")
        state.change(TextFieldValue("ab", TextRange(0, 2)))
        state.toggle(Mark.CODE)
        state.change(TextFieldValue("ab", TextRange(0)))
        state.type("x")
        assertEquals("xab", state.value.text)
        assertEquals(listOf(MarkRange(1u, 3u, Mark.CODE)), state.marks)
    }

    @Test
    fun aLetterTypedBeforeAMentionThatStartsWithItMovesTheMention() {
        val state = ComposerState()
        state.type("@S")
        state.mention(sam)
        state.change(TextFieldValue(state.value.text, TextRange(0)))
        state.type("S")
        assertEquals("SSam Example ", state.value.text)
        assertEquals(listOf(MentionRange(1u, 12u, "8:orgid:sam", MentionTarget.PERSON)), state.mentions)
    }

    @Test
    fun aMentionInFormattedTextKeepsTheMarksAroundIt() {
        val state = ComposerState()
        state.toggle(Mark.BOLD)
        state.type("Hello @Sa")
        state.mention(sam)
        assertEquals("Hello Sam Example ", state.value.text)
        assertEquals(listOf(MarkRange(0u, 6u, Mark.BOLD), MarkRange(17u, 18u, Mark.BOLD)), state.marks)
        assertEquals(listOf(MentionRange(6u, 17u, "8:orgid:sam", MentionTarget.PERSON)), state.mentions)
    }

    @Test
    fun aSendEmptiesTheBoxAndTheNextMessageStartsPlain() {
        val state = ComposerState()
        state.toggle(Mark.BOLD)
        state.type("Bold")
        val (draft, mode) = state.take()
        assertEquals("Bold", draft.text)
        assertEquals(listOf(MarkRange(0u, 4u, Mark.BOLD)), draft.marks)
        assertEquals(Mode.New, mode)
        assertEquals("", state.value.text)
        assertFalse(state.isOn(Mark.BOLD))
        state.type("plain")
        assertTrue(state.marks.isEmpty())
    }

    @Test
    fun aFailedSendGivesItsDraftBackOnlyToAnEmptyBox() {
        val state = ComposerState()
        state.type("first")
        val (first, mode) = state.take()
        state.end(first, mode, "It failed.")
        assertEquals("first", state.value.text)
        assertEquals("It failed.", state.problem)
        val (again, _) = state.take()
        state.type("typed since")
        state.end(again, Mode.New, "It failed again.")
        assertEquals("typed since", state.value.text)
        assertEquals("It failed again.", state.problem)
    }

    @Test
    fun aHeldSendKeepsTheDraftUntilItEnds() {
        val state = ComposerState()
        state.type("first")
        val (first, mode) = state.take(hold = true)
        assertEquals("first", state.value.text)
        assertFalse(state.canSend)
        state.end(first, mode, "It failed.")
        assertEquals("first", state.value.text)
        assertEquals("It failed.", state.problem)
        assertTrue(state.canSend)
        val (again, _) = state.take(hold = true)
        state.end(again, Mode.New, null)
        assertEquals("", state.value.text)
        assertFalse(state.held)
    }

    @Test
    fun aPickReadsTheAtSignFromTheTextAsItIsNow() {
        val state = ComposerState()
        state.type("Hi @Sa")
        state.change(TextFieldValue("@Sa", TextRange(3)))
        state.mention(sam)
        assertEquals("Sam Example ", state.value.text)
        assertEquals(listOf(MentionRange(0u, 11u, "8:orgid:sam", MentionTarget.PERSON)), state.mentions)
        state.change(TextFieldValue("plain", TextRange(5)))
        state.mention(sam)
        assertEquals("plain", state.value.text)
    }

    @Test
    fun aListGoesOnTheLinesOfTheSelectionAndANewLineContinuesIt() {
        val state = ComposerState()
        state.type("Plan\none")
        state.toggle(LineKind.BULLET)
        assertEquals(listOf(LineKind.PARAGRAPH, LineKind.BULLET), state.kinds)
        assertTrue(state.isOn(LineKind.BULLET))
        state.type("\ntwo")
        assertEquals(listOf(LineKind.PARAGRAPH, LineKind.BULLET, LineKind.BULLET), state.kinds)
        assertEquals(state.kinds, state.draft().kinds)
        state.change(TextFieldValue(state.value.text, TextRange(0, state.value.text.length)))
        assertFalse(state.isOn(LineKind.BULLET))
        state.toggle(LineKind.NUMBERED)
        assertEquals(List(3) { LineKind.NUMBERED }, state.kinds)
        state.toggle(LineKind.NUMBERED)
        assertTrue(state.kinds.isEmpty())
    }

    @Test
    fun enterOnAnEmptyItemEndsTheListAndADeleteJoinsTheLines() {
        val state = ComposerState()
        state.toggle(LineKind.QUOTE)
        state.type("said")
        state.type("\n")
        assertEquals("said\n", state.value.text)
        assertEquals(listOf(LineKind.QUOTE, LineKind.QUOTE), state.kinds)
        state.type("\n")
        assertEquals("said\n", state.value.text)
        assertEquals(listOf(LineKind.QUOTE), state.kinds)
        state.type("after")
        state.change(TextFieldValue("saidafter", TextRange(4)))
        assertEquals(listOf(LineKind.QUOTE), state.kinds)
    }

    @Test
    fun aLinkGoesOnTheSelectionAndComesOffAgain() {
        val state = ComposerState()
        state.type("see the plan")
        state.change(TextFieldValue("see the plan", TextRange(8, 12)))
        assertEquals("plan", state.linkText())
        state.link("", "https://example.test/plan")
        assertEquals(listOf(LinkRange(8u, 12u, "https://example.test/plan")), state.links)
        state.change(TextFieldValue("see the plan", TextRange(10)))
        assertEquals("plan", state.linkText())
        state.link("notes", "https://example.test/notes")
        assertEquals("see the notes", state.value.text)
        assertEquals(listOf(LinkRange(8u, 13u, "https://example.test/notes")), state.links)
        state.unlink()
        assertTrue(state.links.isEmpty())
        assertNull(state.linkAt())
        state.unlink()
        state.change(TextFieldValue(state.value.text, TextRange(0)))
        state.link("", "https://example.test")
        assertEquals("https://example.testsee the notes", state.value.text)
    }

    @Test
    fun anEmojiGoesInPlaceOfTheSelection() {
        val state = ComposerState()
        state.type("ok then")
        state.change(TextFieldValue("ok then", TextRange(0, 2)))
        state.insert("\uD83D\uDC4D")
        assertEquals("\uD83D\uDC4D then", state.value.text)
        assertEquals(TextRange(2), state.value.selection)
    }

    @Test
    fun theLinesMapTheCursorPastEachPrefix() {
        val lines = Lines.of("a\nbb\nc", listOf(LineKind.PARAGRAPH, LineKind.NUMBERED, LineKind.NUMBERED))
        assertEquals(listOf("", "1. ", "2. "), lines.prefixes)
        assertEquals(0, lines.originalToTransformed(0))
        assertEquals(5, lines.originalToTransformed(2))
        assertEquals(2, lines.endOf(2))
        assertEquals(11, lines.originalToTransformed(5))
        assertEquals(2, lines.transformedToOriginal(3))
        assertEquals(3, lines.transformedToOriginal(6))
        assertEquals(5, lines.transformedToOriginal(11))
        val quoted = Lines.of("q", listOf(LineKind.QUOTE, LineKind.BULLET))
        assertEquals(listOf("\u2503 "), quoted.prefixes)
        assertEquals(1, Lines.of("x\ny", listOf(LineKind.BULLET)).prefixes.count { it.isNotEmpty() })
    }
}
