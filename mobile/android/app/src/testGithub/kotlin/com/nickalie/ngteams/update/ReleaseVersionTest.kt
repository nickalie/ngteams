package com.nickalie.ngteams.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class ReleaseVersionTest {
    private fun v(text: String) = requireNotNull(ReleaseVersion.parse(text)) { text }

    @Test
    fun aReleaseVersionIsFourNumbers() {
        assertEquals("0.1.0.123", v("0.1.0.123").toString())
        for (bad in listOf("0.1.0", "0.1.0.1.2", "v0.1.0.1", "0.1.0.x", "0.1..1", "", "0.1.0.-1", "0.1.0.1 ")) {
            assertNull(bad, ReleaseVersion.parse(bad))
        }
        assertNull(ReleaseVersion.parse("0.1.0.1234567890123456789"))
    }

    @Test
    fun versionsCompareByNumberNotByText() {
        assertTrue(v("0.1.0.10") > v("0.1.0.9"))
        assertTrue(v("0.2.0.1") > v("0.1.9.999"))
        assertTrue(v("1.0.0.0") > v("0.99.99.99"))
        assertEquals(0, v("0.1.0.7").compareTo(v("0.1.0.7")))
        assertTrue(v("0.1.0.7") < v("0.1.1.0"))
    }
}
