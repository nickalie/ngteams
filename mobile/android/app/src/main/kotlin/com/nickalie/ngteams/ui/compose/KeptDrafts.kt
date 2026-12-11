package com.nickalie.ngteams.ui.compose

import androidx.lifecycle.ViewModel

/**
 * The compose box of each chat of each account, as the desktop keeps a chat's box: its text, marks, reply or edit
 * stay while another chat or the chat list shows, and over a new activity (a rotation). They stay in memory only, as
 * the desktop's do.
 */
class KeptDrafts : ViewModel() {
    private val boxes = mutableMapOf<Pair<String, String>, ComposerState>()

    /** The box of [chat] of [account]: the kept one, or a new empty one. */
    fun box(
        account: String,
        chat: String,
    ): ComposerState = boxes.getOrPut(account to chat) { ComposerState() }

    /** Only [accounts] stay: the boxes of an account that went go with it. */
    fun keepOnly(accounts: Collection<String>) {
        boxes.keys.removeAll { it.first !in accounts }
    }
}
