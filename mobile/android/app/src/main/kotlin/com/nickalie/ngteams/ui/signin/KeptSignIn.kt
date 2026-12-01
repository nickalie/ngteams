package com.nickalie.ngteams.ui.signin

import android.os.Bundle
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import com.nickalie.ngteams.core.ffi.AccountInfo

private const val FORM = "sign-in"
private const val ASKED = "asked"
private const val AGAIN = "again"

/**
 * The sign-in form that shows, over a new activity. The form stays in memory with its passwords. A new process gets
 * only the fields of [SignInState.saved]. [asked] (the number of the sign-in) and the account that signs in again
 * tell one sign-in from the next. Its sends run in its scope, so a new activity also gets their result: [signedIn].
 */
class KeptSignIn(
    handle: SavedStateHandle,
) : ViewModel() {
    private var kept: SignInState? = null
    private var keptAsked = 0
    private var restored: Bundle? = handle.get<Bundle>(FORM)

    /** The account that signed in, until the accounts take it ([taken]). */
    var signedIn: AccountInfo? by mutableStateOf(null)
        private set

    init {
        handle.setSavedStateProvider(FORM) { saved() }
    }

    /** What a new process gets: the fields of the kept form that are not secret, and which sign-in it is. */
    fun saved(): Bundle {
        val form = kept ?: return Bundle()
        return form.saved().apply {
            putInt(ASKED, keptAsked)
            putString(AGAIN, form.again?.id)
        }
    }

    /** The form of the sign-in [asked] for [again]: the kept one, or a new one. */
    fun form(
        asked: Int,
        again: AccountInfo?,
    ): SignInState {
        kept?.takeIf { keptAsked == asked && it.again?.id == again?.id }?.let { return it }
        val saved =
            restored?.takeIf { it.containsKey(ASKED) && it.getInt(ASKED) == asked && it.getString(AGAIN) == again?.id }
        restored = null
        val form = SignInState(again, saved)
        kept = form
        keptAsked = asked
        return form
    }

    /** The sign-in closed: its form and its passwords go. */
    fun drop() {
        kept = null
    }

    /** [account] signed in: the form goes, and the accounts get the account. */
    fun signed(account: AccountInfo) {
        drop()
        signedIn = account
    }

    /** The accounts show [signedIn]. */
    fun taken() {
        signedIn = null
    }
}
