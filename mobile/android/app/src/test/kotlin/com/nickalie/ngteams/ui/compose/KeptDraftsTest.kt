package com.nickalie.ngteams.ui.compose

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Test

/** Each chat of each account keeps its own box until its account goes. */
class KeptDraftsTest {
    @Test
    fun eachChatKeepsItsBoxUntilItsAccountGoes() {
        val drafts = KeptDrafts()
        val sam = drafts.box("a", "sam")
        sam.change(TextFieldValue("kept", TextRange(4)))
        assertSame(sam, drafts.box("a", "sam"))
        assertEquals("kept", drafts.box("a", "sam").value.text)
        assertNotSame(sam, drafts.box("a", "casey"))
        assertNotSame(sam, drafts.box("b", "sam"))
        val other = drafts.box("b", "sam")
        drafts.keepOnly(listOf("b"))
        assertEquals("", drafts.box("a", "sam").value.text)
        assertSame(other, drafts.box("b", "sam"))
    }
}
