package com.nickalie.ngteams.ui

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.signin.SignInScreen
import com.nickalie.ngteams.ui.signin.SignInState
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
    ) {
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
}
