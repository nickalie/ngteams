package com.nickalie.ngteams.ui.signin

import android.os.Bundle
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import com.nickalie.ngteams.core.ffi.AccountInfo

private const val FORM = "sign-in"
private const val ASKED = "asked"
private const val AGAIN = "again"

/**
 * The sign-in form that shows, over a new activity. The form stays in memory with its passwords. A new process gets
 * only the fields of [SignInState.saved]. [asked] (the number of the sign-in) and the account that signs in again
 * tell one sign-in from the next.
 */
class KeptSignIn(
    handle: SavedStateHandle,
) : ViewModel() {
    private var kept: SignInState? = null
    private var keptAsked = 0
    private var restored: Bundle? = handle.get<Bundle>(FORM)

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
}

/**
 * The fields that are not secret, for a new process. A password, the setup code and the new-password form stay
 * only in memory: the new-password form needs the old password, so a new process shows the sign-in form.
 */
fun SignInState.saved(): Bundle =
    Bundle().apply {
        (stage as? Stage.Setup)?.let { setup ->
            putString(STAGE, SETUP)
            putBoolean(SETUP_CODE, setup.codeRequired)
        }
        putString(SERVER, server)
        putString(USER, user)
        caFile?.let { chosen ->
            putString(CA_NAME, chosen.name)
            putString(CA_PATH, chosen.path)
        }
        putString(DISPLAY_NAME, displayName)
    }
