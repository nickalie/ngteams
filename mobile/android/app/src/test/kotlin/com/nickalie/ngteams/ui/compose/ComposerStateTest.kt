package com.nickalie.ngteams.ui.compose

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.Mark
import com.nickalie.ngteams.core.ffi.MarkRange
import com.nickalie.ngteams.core.ffi.MentionRange
import com.nickalie.ngteams.core.ffi.Presence
import com.nickalie.ngteams.ui.face
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The box's text, marks and mentions follow each change of the field. */
class ComposerStateTest {
    private val sam =
        Candidate("8:orgid:sam", "Sam Example", null, face("Sam Example"), Presence.AVAILABLE, false)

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
        assertEquals(listOf(MentionRange(5u, 16u, "8:orgid:sam")), state.mentions)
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
        assertEquals(listOf(MentionRange(1u, 12u, "8:orgid:sam")), state.mentions)
    }

    @Test
    fun aMentionInFormattedTextKeepsTheMarksAroundIt() {
        val state = ComposerState()
        state.toggle(Mark.BOLD)
        state.type("Hello @Sa")
        state.mention(sam)
        assertEquals("Hello Sam Example ", state.value.text)
        assertEquals(listOf(MarkRange(0u, 6u, Mark.BOLD), MarkRange(17u, 18u, Mark.BOLD)), state.marks)
        assertEquals(listOf(MentionRange(6u, 17u, "8:orgid:sam")), state.mentions)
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
        assertEquals(listOf(MentionRange(0u, 11u, "8:orgid:sam")), state.mentions)
        state.change(TextFieldValue("plain", TextRange(5)))
        state.mention(sam)
        assertEquals("plain", state.value.text)
    }
}
