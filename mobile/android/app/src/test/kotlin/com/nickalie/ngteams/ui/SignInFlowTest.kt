package com.nickalie.ngteams.ui

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.MicrosoftSignInEnd
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.signin.Kind
import com.nickalie.ngteams.ui.signin.SignInScreen
import com.nickalie.ngteams.ui.signin.SignInState
import com.nickalie.ngteams.ui.signin.choose
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val USER = "alex@example.test"
private const val PASSWORD = "correct horse battery"

/** The own-server sign-in with the steps of a test: the checks, the forms that follow, the errors. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class SignInFlowTest {
    @get:Rule
    val compose = createComposeRule()

    private val signed = mutableListOf<AccountInfo>()
    private var cancelled = false
    private var back: OnBackPressedDispatcher? = null

    private fun show(
        signIns: FakeSignIns,
        state: SignInState = SignInState(),
        cancel: Boolean = false,
        kind: Kind = Kind.Own,
    ) {
        state.choose(kind)
        val theme = themes().first { it.key == LIGHT_KEY }
        compose.setContent {
            back = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher
            NgTeamsTheme(theme) {
                SignInScreen(
                    state = state,
                    signIns = signIns,
                    keepCa = { CaChoice("ca.pem", "/kept/ca.pem") },
                    onSignIn = { signed += it },
                    onCancel = if (cancel) ({ cancelled = true }) else null,
                )
            }
        }
    }

    private fun type(
        field: String,
        text: String,
    ) {
        compose.onNodeWithTag("sign-in-$field").performScrollTo().performTextReplacement(text)
    }

    private fun send() {
        compose.onNodeWithTag("sign-in-send").performScrollTo().performClick()
        compose.waitForIdle()
    }

    private fun fill(password: String = PASSWORD) {
        type("server", SERVER)
        type("user", USER)
        type("password", password)
    }

    private fun status(text: String) {
        compose.onNodeWithTag("sign-in-status").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText(text).assertIsDisplayed()
    }

    @Test
    fun theFieldsAreCheckedBeforeTheServerIsAsked() {
        val signIns = FakeSignIns()
        show(signIns)
        compose.onNodeWithTag("sign-in-cancel").assertDoesNotExist()
        send()
        status("Enter your server's address, like https://chat.example.com")
        type("server", "http://chat.example.test")
        send()
        status("Enter your server's address, like https://chat.example.com")
        type("server", SERVER)
        type("user", "alex")
        send()
        status("Enter your user name on the server, like name@example.com")
        type("user", USER)
        send()
        status("Enter your password")
        assertEquals(emptyList<String>(), signIns.calls.filter { !it.startsWith("needsAdmin") })
    }

    @Test
    fun aSignInGivesTheAccount() {
        val alex = account(USER, "Alex Example")
        val signIns = FakeSignIns(OwnSignInEnd.Signed(alex))
        show(signIns)
        fill()
        send()
        assertEquals(listOf(alex), signed)
        assertEquals("signIn null $SERVER  $USER $PASSWORD", signIns.calls.last())
    }

    @Test
    fun aWrongPasswordIsSaidAndThePasswordGoes() {
        val signIns = FakeSignIns(OwnSignInEnd.Failed("The user name or password isn't right."))
        val state = SignInState()
        show(signIns, state)
        fill("wrong")
        send()
        status("The user name or password isn't right.")
        assertEquals("", state.password)
        assertEquals(emptyList<AccountInfo>(), signed)
        // an edit takes the line away
        type("password", "again")
        compose.onNodeWithTag("sign-in-status").assertDoesNotExist()
    }

    @Test
    fun aNewServerShowsTheFormOfTheFirstAdministrator() {
        val admin = account("root@example.test", "Root Example")
        val signIns =
            FakeSignIns(
                OwnSignInEnd.NeedsAdmin(codeRequired = true),
                OwnSignInEnd.SetupFailed("The setup code isn't right.", code = true, adminExists = false),
                OwnSignInEnd.Signed(admin),
            )
        val state = SignInState()
        show(signIns, state)
        fill()
        send()
        compose.onNodeWithText("Create the administrator account").assertIsDisplayed()
        compose.onNodeWithText("Server: $SERVER").assertIsDisplayed()
        send()
        status("Enter the setup code the server printed when it started.")
        type("code", "WRONG")
        type("display-name", "Root Example")
        send()
        status("Use a password of at least 8 characters.")
        type("new-password", PASSWORD)
        type("confirm", "$PASSWORD!")
        send()
        status("The passwords don't match.")
        type("confirm", PASSWORD)
        send()
        status("The setup code isn't right.")
        assertEquals("", state.code)
        type("code", "RIGHT")
        send()
        assertEquals(listOf(admin), signed)
        assertEquals("createAdmin $SERVER RIGHT $USER Root Example $PASSWORD", signIns.calls.last())
    }

    @Test
    fun aServerWithAnAdministratorByNowGoesBackToTheSignIn() {
        val signIns =
            FakeSignIns(
                OwnSignInEnd.NeedsAdmin(codeRequired = false),
                OwnSignInEnd.SetupFailed("This server has an administrator now.", code = false, adminExists = true),
            )
        show(signIns)
        fill()
        send()
        compose.onNodeWithTag("sign-in-code").assertDoesNotExist()
        type("display-name", "Root Example")
        type("new-password", PASSWORD)
        type("confirm", PASSWORD)
        send()
        compose.onNodeWithText("Sign in to Teams").assertIsDisplayed()
        status("This server has an administrator now.")
    }

    @Test
    fun theAddressOfANewServerShowsTheSetupAndBackReturns() {
        val signIns = FakeSignIns().apply { needsAdmin = false }
        val state = SignInState()
        show(signIns, state)
        compose.onNodeWithTag("sign-in-server").performClick()
        type("server", SERVER)
        // the focus leaves the address
        compose.onNodeWithTag("sign-in-user").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Create the administrator account").assertIsDisplayed()
        assertEquals(listOf("needsAdmin $SERVER "), signIns.calls)

        compose.onNodeWithTag("sign-in-back").performScrollTo().performClick()
        compose.onNodeWithText("Sign in to Teams").assertIsDisplayed()
    }

    @Test
    fun aPasswordThatMustChangeIsReplaced() {
        val casey = account("casey@example.test", "Casey Example")
        val signIns =
            FakeSignIns(
                OwnSignInEnd.MustChangePassword,
                OwnSignInEnd.Failed("The user name or password isn't right."),
                OwnSignInEnd.Signed(casey),
            )
        show(signIns)
        fill()
        send()
        compose.onNodeWithText("Choose a new password").assertIsDisplayed()
        compose.onNodeWithText("User name: $USER").assertIsDisplayed()
        type("new-password", PASSWORD)
        type("confirm", PASSWORD)
        send()
        status("Choose a password that isn't the current one.")
        type("new-password", "a new password")
        type("confirm", "a new password")
        send()
        status("The user name or password isn't right.")
        compose.onNodeWithText("Choose a new password").assertExists()
        send()
        assertEquals(listOf(casey), signed)
        assertEquals("changePassword null $SERVER $USER $PASSWORD a new password", signIns.calls.last())
    }

    @Test
    fun aSignInThatFailsAfterTheChangeAsksForTheNewPassword() {
        val said = "The server can't be reached. Your new password is set: sign in with it."
        val signIns = FakeSignIns(OwnSignInEnd.MustChangePassword, OwnSignInEnd.PasswordChanged(said))
        show(signIns)
        fill()
        send()
        type("new-password", "a new password")
        type("confirm", "a new password")
        send()
        compose.onNodeWithText("Sign in to Teams").assertIsDisplayed()
        status(said)
    }

    @Test
    fun anAccountAgainHasItsServerFixedAndNoCaField() {
        val alex = account(USER, "Alex Example")
        val signIns = FakeSignIns(OwnSignInEnd.Signed(alex))
        show(signIns, SignInState(again = alex), cancel = true)
        compose.onNodeWithText("Enter your password to sign in again.").assertIsDisplayed()
        compose.onNodeWithTag("sign-in-server").assertIsNotEnabled()
        compose.onNodeWithTag("sign-in-user").assertIsNotEnabled()
        compose.onNodeWithTag("sign-in-ca-file").assertDoesNotExist()
        type("password", PASSWORD)
        send()
        assertEquals("signIn ${alex.id} $SERVER  $USER $PASSWORD", signIns.calls.last())

        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        assertEquals(true, cancelled)
    }

    @Test
    fun backDoesNothingWhileTheSignInRuns() {
        val alex = account(USER, "Alex Example")
        val held = CompletableDeferred<Unit>()
        val signIns = FakeSignIns(OwnSignInEnd.Signed(alex)).apply { this.held = held }
        show(signIns, cancel = true)
        fill()
        send()
        compose.waitUntil { signIns.calls.any { it.startsWith("held signIn") } }
        compose.runOnIdle { requireNotNull(back).onBackPressed() }
        compose.waitForIdle()
        assertEquals(false, cancelled)
        compose.onNodeWithTag("sign-in-send").assertIsNotEnabled()

        held.complete(Unit)
        compose.waitUntil { signed.isNotEmpty() }
        assertEquals(listOf(alex), signed)
        assertEquals(false, cancelled)
    }

    @Test
    fun aStoppedFacadeIsSaid() {
        show(FakeSignIns())
        fill()
        send()
        status("The sign-in did not go through. Try again.")
    }

    @Test
    fun microsoft365IsTheDefaultAndItsAccountIsChecked() {
        val signIns = FakeSignIns()
        val state = SignInState()
        show(signIns, state, kind = Kind.Microsoft)
        compose
            .onNodeWithText("Enter your work account. Microsoft's sign-in opens in a window of its own.")
            .assertExists()
        compose.onNodeWithTag("sign-in-server").assertDoesNotExist()
        send()
        status("Enter your work account, like name@company.com")
        type("account", "morgan")
        send()
        status("Enter your work account, like name@company.com")
        assertEquals(emptyList<String>(), signIns.calls)
        // the choice keeps what each form holds
        compose.onNodeWithTag("sign-in-kind-own").performClick()
        compose.onNodeWithTag("sign-in-server").assertExists()
        compose.onNodeWithTag("sign-in-status").assertDoesNotExist()
        compose.onNodeWithTag("sign-in-kind-microsoft").performClick()
        compose.onNodeWithTag("sign-in-account").assertTextContains("morgan")
    }

    @Test
    fun aMicrosoftSignInWaitsForItsWindowAndGivesTheAccount() {
        val morgan = AccountInfo("morgan@example.test", "morgan@example.test", "Morgan Example", null, true, false)
        val held = CompletableDeferred<Unit>()
        val signIns =
            FakeSignIns().apply {
                microsoftEnds += MicrosoftSignInEnd.Signed(morgan)
                this.held = held
            }
        show(signIns, kind = Kind.Microsoft)
        type("account", " ${morgan.upn} ")
        send()
        compose.waitUntil { signIns.calls.any { it.startsWith("held microsoft") } }
        status("Finish signing in in Microsoft's window that opened.")
        compose.onNodeWithTag("sign-in-kind-own").assertIsNotEnabled()
        held.complete(Unit)
        compose.waitUntil { signed.isNotEmpty() }
        assertEquals(listOf(morgan), signed)
        assertEquals("microsoft ${morgan.upn}", signIns.calls.last())
    }

    @Test
    fun aMicrosoftSignInThatStoredNothingSaysWhy() {
        val reason = "the sign-in stored nothing: the sign-in window was closed before the sign-in finished"
        val signIns = FakeSignIns().apply { microsoftEnds += MicrosoftSignInEnd.Failed(reason) }
        show(signIns, kind = Kind.Microsoft)
        type("account", "morgan@example.test")
        send()
        status(reason)
        assertEquals(emptyList<AccountInfo>(), signed)
        // a stopped facade is said as for an own server
        send()
        status("The sign-in did not go through. Try again.")
    }

    @Test
    fun aRefusedHostIsAddedAfterTheUserAgreesAndTheSignInContinues() {
        val morgan = AccountInfo("morgan@example.test", "morgan@example.test", "Morgan Example", null, true, false)
        val signIns =
            FakeSignIns().apply {
                microsoftEnds += MicrosoftSignInEnd.HostRefused("idp.example.test")
                microsoftEnds += MicrosoftSignInEnd.Signed(morgan)
            }
        show(signIns, kind = Kind.Microsoft)
        type("account", morgan.upn)
        send()
        compose.waitUntil { compose.onAllNodesWithTag("ms-host-dialog").fetchSemanticsNodes().isNotEmpty() }
        compose
            .onNodeWithText(
                "The sign-in went to idp.example.test, your organization's sign-in page. Add it to the sign-in " +
                    "pages of ${morgan.upn} and continue?",
            ).assertExists()
        compose.onNodeWithTag("ms-host-add").performClick()
        compose.waitUntil { signed.isNotEmpty() }
        assertEquals(listOf(morgan), signed)
        assertEquals(
            listOf("microsoft ${morgan.upn}", "allowHost ${morgan.upn} idp.example.test", "microsoft ${morgan.upn}"),
            signIns.calls,
        )
    }

    @Test
    fun aRefusedHostThatTheUserDoesNotAddIsNamedWithoutAFile() {
        val signIns = FakeSignIns().apply { microsoftEnds += MicrosoftSignInEnd.HostRefused("idp.example.test") }
        show(signIns, kind = Kind.Microsoft)
        type("account", "morgan@example.test")
        send()
        compose.waitUntil { compose.onAllNodesWithTag("ms-host-dialog").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("ms-host-decline").performClick()
        compose.onNodeWithTag("ms-host-dialog").assertDoesNotExist()
        status("the sign-in window refused idp.example.test, your organization's sign-in page")
        assertEquals(listOf("microsoft morgan@example.test"), signIns.calls)
        assertEquals(emptyList<AccountInfo>(), signed)
    }

    @Test
    fun aMicrosoftAccountAgainHasItsAccountFixedAndNoChoice() {
        val morgan = AccountInfo("morgan@example.test", "morgan@example.test", "Morgan Example", null, false, false)
        show(FakeSignIns(), SignInState(again = morgan), kind = Kind.Own)
        compose.onNodeWithTag("sign-in-kind").assertDoesNotExist()
        compose.onNodeWithTag("sign-in-account").assertTextContains(morgan.upn).assertIsNotEnabled()
    }
}
