package com.nickalie.ngteams.ui.accounts

import com.nickalie.ngteams.core.ffi.AccountInfo

/** The name the account shows: its display name, else its user name. */
fun AccountInfo.shownName(): String = name?.takeIf { it.isNotBlank() } ?: upn

/** What tells the account apart beside its name: its user name, and the host of its own server. */
fun AccountInfo.detail(): String {
    val host = server?.removePrefix("https://")
    return if (host == null) upn else "$upn · $host"
}

/** Up to two initials: of the first two words, or the first letter of one word. */
fun initials(name: String): String {
    val words = name.substringBefore('@').split(' ', '.', '_', '-').filter { it.isNotBlank() }
    return words
        .take(2)
        .mapNotNull { word -> word.firstOrNull { it.isLetterOrDigit() }?.uppercaseChar() }
        .joinToString("")
}
