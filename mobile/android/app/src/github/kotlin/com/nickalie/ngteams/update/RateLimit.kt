package com.nickalie.ngteams.update

import java.io.File
import java.io.IOException
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException

/** The longest wait taken from the headers of GitHub. */
const val WAIT_MAX_MS = 60L * 60 * 1000

/** How long after the wait of GitHub the next check runs. */
const val RETRY_MARGIN_MS = 30L * 1000

/** The wait after a rate limit for which GitHub gave no time. */
const val NO_WAIT_GIVEN_MS = 60L * 1000

/**
 * The cap on the doubling after rate limits in a row. One wait of GitHub and the margin can be longer ([HOLD_MAX_MS]).
 */
const val DEFER_MAX_MS = WAIT_MAX_MS

/**
 * GitHub refused a request for its rate limit. [waitMs] is the wait that GitHub asks for, at most [WAIT_MAX_MS], or
 * null when GitHub gave none. As the desktop updater, nothing shows to the user for it.
 */
class RateLimited(
    val waitMs: Long?,
) : IOException("GitHub is limiting requests")

/**
 * The rate limit of an answer with [status], or null when the answer is not a rate limit. A 429 is always a rate
 * limit. A 403 is one only if GitHub marks it so: `X-RateLimit-Remaining: 0`, a `Retry-After`, or a [body] that names
 * a rate limit. The wait is `Retry-After` (seconds or an HTTP date), else the time until `X-RateLimit-Reset`, both
 * against the `Date` of the answer (else [nowMs]).
 */
fun rateLimit(
    status: Int,
    header: (String) -> String?,
    body: () -> String,
    nowMs: Long,
): RateLimited? {
    val value = { name: String -> header(name)?.trim() }
    val limited =
        when (status) {
            429 -> {
                true
            }

            403 -> {
                value("X-RateLimit-Remaining") == "0" ||
                    value("Retry-After") != null ||
                    body().lowercase().contains("rate limit")
            }

            else -> {
                false
            }
        }
    if (!limited) return null
    val now = value("Date")?.let(::httpDateMs) ?: nowMs
    val retryAfter =
        value("Retry-After")?.let { retry ->
            retry.toLongOrNull()?.let { it * 1000 } ?: httpDateMs(retry)?.let { (it - now).coerceAtLeast(0) }
        }
    val untilReset = value("X-RateLimit-Reset")?.toLongOrNull()?.let { (it * 1000 - now).coerceAtLeast(0) }
    return RateLimited((retryAfter ?: untilReset)?.coerceIn(0, WAIT_MAX_MS))
}

private fun httpDateMs(text: String): Long? =
    try {
        ZonedDateTime.parse(text, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli()
    } catch (_: DateTimeParseException) {
        null
    }

/**
 * The delay of the next check after the `deferrals + 1`-th rate limit in a row, for which GitHub asked [waitMs]: the
 * wait and [RETRY_MARGIN_MS], doubled for each earlier limit in a row up to [DEFER_MAX_MS], but never under the wait.
 */
fun retryDelayMs(
    waitMs: Long?,
    deferrals: Int,
): Long {
    val least = (waitMs ?: NO_WAIT_GIVEN_MS) + RETRY_MARGIN_MS
    val doubled = if (deferrals >= MAX_DOUBLINGS) Long.MAX_VALUE else least shl deferrals
    return doubled.coerceAtMost(DEFER_MAX_MS).coerceAtLeast(least)
}

/** Enough doublings to pass [DEFER_MAX_MS] from any wait, and few enough that a shift cannot overflow. */
private const val MAX_DOUBLINGS = 20

/** The longest hold: the longest wait of GitHub and the margin after it ([retryDelayMs]). */
const val HOLD_MAX_MS = WAIT_MAX_MS + RETRY_MARGIN_MS

/**
 * The time before which no request goes to GitHub, kept in [file] so that a new process also waits. A time further
 * away than any delay (a clock that moved back) counts as [HOLD_MAX_MS] from [now].
 */
class RetryHold(
    private val file: File,
    private val now: () -> Long,
) {
    /** How long requests must still wait, 0 when they need not. */
    fun remainingMs(): Long {
        val until = runCatching { file.readText().trim().toLong() }.getOrNull() ?: return 0
        return (until - now()).coerceIn(0, HOLD_MAX_MS)
    }

    /** Holds requests back for [delayMs] from now. */
    fun hold(delayMs: Long) {
        runCatching { file.writeText((now() + delayMs).toString()) }
    }
}
