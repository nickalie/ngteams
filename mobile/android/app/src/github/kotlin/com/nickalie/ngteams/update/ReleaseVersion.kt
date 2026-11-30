package com.nickalie.ngteams.update

/**
 * A release version, `<workspace version>.<run number>` (`0.1.0.123`, tag `v0.1.0.123`): four numbers, compared in
 * order, as the desktop updater compares them (crates/teams-update).
 */
data class ReleaseVersion(
    val parts: List<Long>,
) : Comparable<ReleaseVersion> {
    override fun compareTo(other: ReleaseVersion): Int =
        parts.zip(other.parts).map { (a, b) -> a.compareTo(b) }.firstOrNull { it != 0 } ?: 0

    override fun toString(): String = parts.joinToString(".")

    companion object {
        private const val COUNT = 4
        private val NUMBER = Regex("""\d{1,18}""")

        /** [text] as a version: exactly four dot-separated decimal numbers, else null. */
        fun parse(text: String): ReleaseVersion? {
            val numbers = text.split('.')
            if (numbers.size != COUNT || !numbers.all(NUMBER::matches)) return null
            return ReleaseVersion(numbers.map(String::toLong))
        }
    }
}
