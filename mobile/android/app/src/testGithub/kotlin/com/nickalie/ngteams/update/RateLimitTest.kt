package com.nickalie.ngteams.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter

/** Which answers of GitHub are a rate limit, the wait that each carries, and the delay of the next check. */
class RateLimitTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val date = "Wed, 21 Oct 2026 07:28:00 GMT"
    private val dateMs = ZonedDateTime.parse(date, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli()

    /** The wait of an answer with [status], [headers] and [body]; fails when the answer is not a rate limit. */
    private fun waitOf(
        status: Int,
        headers: Map<String, String>,
        body: String = "",
    ): Long? = requireNotNull(limit(status, headers, body)).waitMs

    private fun limit(
        status: Int,
        headers: Map<String, String>,
        body: String = "",
    ) = rateLimit(status, headers::get, { body }, NOW)

    @Test
    fun a429WaitsForItsRetryAfterInSecondsOrAsADateElseTheReset() {
        assertEquals(120_000L, waitOf(429, mapOf("Retry-After" to "120")))
        val at = "Wed, 21 Oct 2026 07:30:30 GMT"
        assertEquals(150_000L, waitOf(429, mapOf("Date" to date, "Retry-After" to at)))
        assertEquals(0L, waitOf(429, mapOf("Date" to date, "Retry-After" to "Wed, 21 Oct 2026 07:00:00 GMT")))
        val reset = (dateMs / 1000 + 42).toString()
        assertEquals(42_000L, waitOf(429, mapOf("Date" to date, "X-RateLimit-Reset" to reset)))
        assertEquals(42_000L, waitOf(429, mapOf("X-RateLimit-Reset" to ((NOW / 1000) + 42).toString())))
    }

    @Test
    fun a403WithNoRequestsLeftWaitsForItsReset() {
        val reset = (dateMs / 1000 + 600).toString()
        val primary = mapOf("Date" to date, "X-RateLimit-Remaining" to "0", "X-RateLimit-Reset" to reset)
        assertEquals(600_000L, waitOf(403, primary))
        assertEquals(30_000L, waitOf(403, primary + ("Retry-After" to "30")))
    }

    @Test
    fun a403MarkedAsTheSecondaryLimitIsOneToo() {
        assertEquals(60_000L, waitOf(403, mapOf("Retry-After" to "60")))
        assertNull(waitOf(403, emptyMap(), """{"message":"You have exceeded a secondary rate limit."}"""))
    }

    @Test
    fun a403ThatIsNotARateLimitOrAnotherStatusIsNone() {
        assertNull(limit(403, emptyMap()))
        assertNull(limit(403, mapOf("X-RateLimit-Remaining" to "59"), """{"message":"Resource not accessible"}"""))
        assertNull(limit(404, mapOf("Retry-After" to "60")))
    }

    @Test
    fun aLimitWithNoWaitOrAnUnreadableOneCarriesNone() {
        assertNull(waitOf(429, emptyMap()))
        assertNull(waitOf(429, mapOf("Retry-After" to "soon")))
        assertNull(waitOf(429, mapOf("X-RateLimit-Reset" to "never")))
    }

    @Test
    fun aVeryLongWaitIsCapped() {
        assertEquals(WAIT_MAX_MS, waitOf(429, mapOf("Retry-After" to "86400")))
        val reset = (dateMs / 1000 + 5 * 3600).toString()
        assertEquals(
            WAIT_MAX_MS,
            waitOf(
                403,
                mapOf(
                    "Date" to date,
                    "X-RateLimit-Remaining" to "0",
                    "X-RateLimit-Reset" to reset,
                ),
            ),
        )
    }

    @Test
    fun theDelayDoublesUpToTheMostButNeverUnderTheWait() {
        assertEquals(NO_WAIT_GIVEN_MS + RETRY_MARGIN_MS, retryDelayMs(null, 0))
        assertEquals(RETRY_MARGIN_MS * 4, retryDelayMs(0, 2))
        assertEquals(WAIT_MAX_MS + RETRY_MARGIN_MS, retryDelayMs(WAIT_MAX_MS, 0))
        assertEquals(WAIT_MAX_MS + RETRY_MARGIN_MS, retryDelayMs(WAIT_MAX_MS, 9))
        assertEquals(DEFER_MAX_MS, retryDelayMs(600_000, Int.MAX_VALUE))
    }

    @Test
    fun theHoldIsKeptInItsFileAndAClockThatMovedBackIsCapped() {
        var now = 1_000L
        val file = File(folder.root, "hold")
        val hold = RetryHold(file) { now }
        assertEquals(0L, hold.remainingMs())
        hold.hold(90_000)
        now += 30_000
        assertEquals(60_000L, RetryHold(file) { now }.remainingMs())
        hold.hold(retryDelayMs(WAIT_MAX_MS, 0))
        assertEquals(WAIT_MAX_MS + RETRY_MARGIN_MS, hold.remainingMs())
        now = -10 * HOLD_MAX_MS
        assertEquals(HOLD_MAX_MS, hold.remainingMs())
        file.writeText("not a time")
        assertEquals(0L, hold.remainingMs())
    }

    private companion object {
        const val NOW = 1_800_000_000_000L
    }
}
