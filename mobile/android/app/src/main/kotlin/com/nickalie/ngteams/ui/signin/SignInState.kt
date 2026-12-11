package com.nickalie.ngteams.ui.signin

import android.os.Bundle
import androidx.annotation.StringRes
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.MicrosoftSignInEnd
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.NewAdminForm
import com.nickalie.ngteams.core.ffi.OwnServerForm
import com.nickalie.ngteams.core.ffi.OwnSignInEnd

private const val STAGE = "stage"
private const val SETUP = "setup"
private const val SETUP_CODE = "setup-code"
private const val SERVER = "server"
private const val USER = "user"
private const val CA_NAME = "ca-name"
private const val CA_PATH = "ca-path"
private const val DISPLAY_NAME = "display-name"
private const val KIND = "kind"
private const val ACCOUNT = "account"

private fun savedCa(saved: Bundle?): CaChoice? {
    val name = saved?.getString(CA_NAME)
    val path = saved?.getString(CA_PATH)
    return if (name != null && path != null) CaChoice(name, path) else null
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
        putString(KIND, kind.name)
        putString(ACCOUNT, account)
    }

/** The shortest password that a server takes (teams-app `MIN_PASSWORD`). */
const val MIN_PASSWORD = 8

/** The sign-in steps of the facade that the sign-in screen calls: Microsoft 365 and an own server. */
interface SignIns {
    /**
     * Signs in the Microsoft 365 account [upn]: Microsoft's page shows in the app's sign-in window until it answers or
     * closes.
     */
    suspend fun microsoft(upn: String): MicrosoftSignInEnd

    /** `true` or `false` (the setup code is required or not) when the server needs its first administrator. */
    suspend fun needsAdmin(server: OwnServerForm): Boolean?

    suspend fun signIn(
        again: String?,
        server: OwnServerForm,
        user: String,
        password: String,
    ): OwnSignInEnd

    /** Adds [host], which the last sign-in of [upn] refused, to the sign-in pages of [upn], after the user agreed. */
    suspend fun allowHost(
        upn: String,
        host: String,
    )

    suspend fun createAdmin(
        server: OwnServerForm,
        admin: NewAdminForm,
    ): OwnSignInEnd

    suspend fun changePassword(
        again: String?,
        server: OwnServerForm,
        user: String,
        current: String,
        new: String,
    ): OwnSignInEnd
}

/** Where the account is, as the desktop asks it: Microsoft 365 (the default) or an own server. */
enum class Kind {
    Microsoft,
    Own,
}

/** The form that shows. */
sealed interface Stage {
    data object SignIn : Stage

    /** The first administrator of a new server, with the field of the setup code if [codeRequired]. */
    data class Setup(
        val codeRequired: Boolean,
    ) : Stage

    data object NewPassword : Stage
}

/** A certificate authority file that the app keeps: its [name] as the user picked it, and the [path] of the copy. */
data class CaChoice(
    val name: String,
    val path: String,
)

/** A text to show: a text of the app ([res], with [arg] if it has one) or a text of the facade ([text]). */
data class Said(
    @param:StringRes val res: Int? = null,
    val text: String? = null,
    val arg: String? = null,
)

/** The identity provider's [host] that the sign-in of [upn] refused: the user can add it. */
data class RefusedHost(
    val upn: String,
    val host: String,
)

/** The sign-in that the server took only to have the password replaced. */
private data class Refused(
    val server: OwnServerForm,
    val user: String,
    val password: String,
)

/**
 * The own-server sign-in of the desktop (`teams_ui::account_prompt`): the sign-in form, the form of the first
 * administrator and the form of a new password, with the same checks and texts. [again] is the account that signs in
 * again; its server and user name are fixed and the certificate authority field does not show. [saved] gives the fields
 * of [SignInState.saved] back, in a new process.
 */
@Stable
class SignInState(
    val again: AccountInfo? = null,
    saved: Bundle? = null,
) {
    var stage: Stage by mutableStateOf(
        if (saved?.getString(STAGE) == SETUP) Stage.Setup(saved.getBoolean(SETUP_CODE)) else Stage.SignIn,
    )
        private set

    /** Where the account is: an account that signs in again keeps its own. */
    var kind: Kind by mutableStateOf(
        when {
            again != null -> if (again.server == null) Kind.Microsoft else Kind.Own
            else -> saved?.getString(KIND)?.let(Kind::valueOf) ?: Kind.Microsoft
        },
    )
        internal set

    /** The work account of a Microsoft 365 sign-in. */
    var account by mutableStateOf(
        again?.upn?.takeIf { again.server == null } ?: saved?.getString(ACCOUNT).orEmpty(),
    )
    var server by mutableStateOf(again?.server ?: saved?.getString(SERVER).orEmpty())
    var user by mutableStateOf(again?.upn ?: saved?.getString(USER).orEmpty())
    var password by mutableStateOf("")
    var caFile: CaChoice? by mutableStateOf(savedCa(saved))
    var code by mutableStateOf("")
    var displayName by mutableStateOf(saved?.getString(DISPLAY_NAME).orEmpty())
    var newPassword by mutableStateOf("")
    var confirm by mutableStateOf("")

    /** A call of the facade runs: the fields and buttons wait. */
    var working by mutableStateOf(false)
        private set

    /** What the line under the form says. */
    var problem: Said? by mutableStateOf(null)
        private set

    /** The host that the dialog asks the user to add, while it shows. */
    var refusedHost: RefusedHost? by mutableStateOf(null)
        internal set

    private var refused: Refused? = null
    private var askedAbout: OwnServerForm? = null

    /** The server is fixed: the account signs in again. */
    val fixed: Boolean get() = again != null

    /** The choice of where the account is shows: a new account, on the sign-in form. */
    val choosing: Boolean get() = again == null && stage == Stage.SignIn

    /** What the line under the form says while a call runs. */
    @get:StringRes
    val workingText: Int
        get() =
            when (stage) {
                Stage.SignIn -> if (kind == Kind.Microsoft) R.string.ms_sign_in_working else R.string.sign_in_working
                is Stage.Setup -> R.string.setup_working
                Stage.NewPassword -> R.string.new_password_working
            }

    /** The text above the fields. */
    @get:StringRes
    val asks: Int
        get() =
            when (stage) {
                Stage.SignIn -> {
                    when {
                        kind == Kind.Microsoft -> R.string.ms_sign_in_asks
                        again == null -> R.string.sign_in_asks
                        again.signedIn -> R.string.sign_in_asks_again
                        else -> R.string.sign_in_asks_first
                    }
                }

                is Stage.Setup -> {
                    R.string.setup_asks
                }

                Stage.NewPassword -> {
                    R.string.new_password_asks
                }
            }

    private fun form(): OwnServerForm = OwnServerForm(address = server.trim(), caFile = caFile?.path.orEmpty())

    /** An edit of a field: the line under the form goes. */
    fun edited() {
        if (!working) problem = null
    }

    /** Says [said] under the form. */
    fun say(said: Said) {
        problem = said
    }

    /** The address can ask the server about its first administrator: a new account, on the sign-in form, idle. */
    private val canAsk: Boolean get() = !fixed && stage == Stage.SignIn && kind == Kind.Own && !working

    /**
     * The address field lost the focus: the server is asked one time for each address and CA file if it needs its
     * first administrator. If it does and the field still names it, the form of the first administrator shows.
     */
    suspend fun serverEntered(signIns: SignIns) {
        val form = form()
        if (!canAsk || !looksLikeServer(form.address) || askedAbout == form) return
        askedAbout = form
        val codeRequired = signIns.needsAdmin(form) ?: return
        if (form() == form && canAsk) {
            stage = Stage.Setup(codeRequired)
            problem = null
        }
    }

    /** Back to the sign-in form from the other forms. */
    fun back() {
        if (working || stage == Stage.SignIn) return
        stage = Stage.SignIn
        refused = null
        problem = null
        askedAbout = null
    }

    /** Sends the form that shows; the account when the sign-in went through. */
    suspend fun submit(signIns: SignIns): AccountInfo? {
        if (working) return null
        val stage = stage
        val check = check(stage)
        return if (check != null) {
            problem = Said(res = check)
            null
        } else {
            working = true
            problem = null
            refusedHost = null
            val ended =
                try {
                    send(signIns, stage)
                } catch (_: MobileException) {
                    null
                } finally {
                    working = false
                }
            after(ended)
        }
    }

    /** What keeps the form of [stage] from going to the server, as the desktop checks it. */
    @StringRes
    private fun check(stage: Stage): Int? =
        when (stage) {
            Stage.SignIn -> {
                if (kind == Kind.Microsoft) {
                    R.string.not_an_account.takeUnless { looksLikeAccount(account.trim()) }
                } else {
                    signInProblem(server, user, password)
                }
            }

            is Stage.Setup -> {
                when {
                    stage.codeRequired && code.trim().isEmpty() -> R.string.no_setup_code
                    !looksLikeAccount(user.trim()) -> R.string.not_a_user
                    displayName.trim().isEmpty() -> R.string.no_display_name
                    else -> newPasswordProblem(newPassword, confirm)
                }
            }

            Stage.NewPassword -> {
                when (val refused = refused) {
                    null -> {
                        R.string.sign_in_stopped
                    }

                    else -> {
                        newPasswordProblem(newPassword, confirm)
                            ?: R.string.same_password.takeIf { newPassword == refused.password }
                    }
                }
            }
        }

    private suspend fun send(
        signIns: SignIns,
        stage: Stage,
    ): OwnSignInEnd? {
        if (stage == Stage.SignIn && kind == Kind.Microsoft) return microsoft(signIns, account.trim())
        return when (stage) {
            Stage.SignIn -> {
                val form = form()
                val user = user.trim()
                // kept in case the server takes the password only to have it replaced
                refused = Refused(form, user, password)
                signIns.signIn(again?.id, form, user, password)
            }

            is Stage.Setup -> {
                val admin =
                    NewAdminForm(
                        code = code.trim().takeIf { stage.codeRequired },
                        user = user.trim(),
                        displayName = displayName.trim(),
                        password = newPassword,
                    )
                signIns.createAdmin(form(), admin)
            }

            Stage.NewPassword -> {
                val refused = checkNotNull(refused)
                signIns.changePassword(again?.id, refused.server, refused.user, refused.password, newPassword)
            }
        }
    }

    /** The form after [ended]; the account when it signed in. */
    private fun after(ended: OwnSignInEnd?): AccountInfo? {
        when (ended) {
            null -> {
                val host = refusedHost?.host
                problem =
                    if (host != null) {
                        Said(res = R.string.ms_host_refused, arg = host)
                    } else {
                        Said(res = R.string.sign_in_stopped)
                    }
            }

            is OwnSignInEnd.Signed -> {
                return ended.account
            }

            is OwnSignInEnd.NeedsAdmin -> {
                stage = Stage.Setup(ended.codeRequired)
            }

            OwnSignInEnd.MustChangePassword -> {
                stage = Stage.NewPassword
                password = ""
            }

            is OwnSignInEnd.Failed -> {
                failed(ended.reason)
            }

            is OwnSignInEnd.PasswordChanged -> {
                // the new password is set: a sign-in again asks for it, never for the old one
                stage = Stage.SignIn
                refused = null
                password = ""
                problem = Said(text = ended.reason)
            }

            is OwnSignInEnd.SetupFailed -> {
                if (ended.adminExists) stage = Stage.SignIn
                if (ended.code) code = ""
                problem = Said(text = ended.reason)
            }
        }
        return null
    }

    private fun failed(reason: String) {
        if (stage == Stage.SignIn) {
            password = ""
            refused = null
        }
        problem = Said(text = reason)
    }
}

/** What is wrong with the fields of the sign-in form, as the desktop checks them. */
@StringRes
fun signInProblem(
    server: String,
    user: String,
    password: String,
): Int? =
    when {
        !looksLikeServer(server.trim()) -> R.string.not_a_server
        !looksLikeAccount(user.trim()) -> R.string.not_a_user
        password.isEmpty() -> R.string.no_password
        else -> null
    }

/** What is wrong with the new password [new] typed again as [confirm]: too short, or the two differ. */
@StringRes
fun newPasswordProblem(
    new: String,
    confirm: String,
): Int? =
    when {
        new.length < MIN_PASSWORD -> R.string.short_password
        new != confirm -> R.string.passwords_differ
        else -> null
    }

/** A server's address: a host, with `https://` before it or no scheme, and no spaces (as the desktop checks it). */
fun looksLikeServer(text: String): Boolean {
    val host = text.removePrefix("https://")
    return host.isNotEmpty() && "://" !in host && !host.startsWith("/") && text.none(Char::isWhitespace)
}

/** An account: `name@domain`, the domain with a dot, no spaces (as the desktop checks it). */
fun looksLikeAccount(text: String): Boolean {
    val at = text.indexOf('@')
    if (at <= 0) return false
    val domain = text.substring(at + 1)
    return "." in domain && '@' !in domain && text.none(Char::isWhitespace)
}

/** The Microsoft 365 sign-in of [upn], its end in the words of the own-server steps; `null` for a refused host. */
private suspend fun SignInState.microsoft(
    signIns: SignIns,
    upn: String,
): OwnSignInEnd? =
    when (val ended = signIns.microsoft(upn)) {
        is MicrosoftSignInEnd.Signed -> {
            OwnSignInEnd.Signed(ended.account)
        }

        is MicrosoftSignInEnd.Failed -> {
            OwnSignInEnd.Failed(ended.reason)
        }

        is MicrosoftSignInEnd.HostRefused -> {
            refusedHost = RefusedHost(upn, ended.host)
            null
        }
    }

/** "Add and continue": the host goes to the account's sign-in pages, and the sign-in starts again. */
suspend fun SignInState.addHost(signIns: SignIns): AccountInfo? {
    val asked = refusedHost?.takeUnless { working }
    refusedHost = null
    val added =
        asked != null &&
            try {
                signIns.allowHost(asked.upn, asked.host)
                true
            } catch (_: MobileException) {
                say(Said(res = R.string.sign_in_stopped))
                false
            }
    return if (added) submit(signIns) else null
}

/** "Don't add": the dialog goes, and the line under the form names the host. */
fun SignInState.declineHost() {
    refusedHost = null
}

/** Chooses where the account is, while the choice shows and no call runs; the line under the form goes. */
fun SignInState.choose(chosen: Kind) {
    if (working || !choosing || chosen == kind) return
    kind = chosen
    edited()
}
