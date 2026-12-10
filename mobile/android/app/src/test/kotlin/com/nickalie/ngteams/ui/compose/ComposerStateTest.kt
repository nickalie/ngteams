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
        state.mention(5, sam)
        assertEquals("Bold Sam Example ", state.value.text)
        assertEquals(listOf(MarkRange(0u, 4u, Mark.BOLD)), state.marks)
        assertEquals(listOf(MentionRange(5u, 16u, "8:orgid:sam")), state.mentions)
    }

    @Test
    fun aDeleteInAMentionTakesTheWholeMention() {
        val state = ComposerState()
        state.type("Hi @S")
        state.mention(3, sam)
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
}
