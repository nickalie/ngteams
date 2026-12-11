package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.MicrosoftSignInEnd
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.signin.Kind
import com.nickalie.ngteams.ui.signin.Said
import com.nickalie.ngteams.ui.signin.SignInScreen
import com.nickalie.ngteams.ui.signin.SignInState
import com.nickalie.ngteams.ui.signin.choose
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import kotlinx.coroutines.runBlocking
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The sign-in in each theme of the desktop: the Microsoft 365 form with a refusal and the dialog that adds the refused
 * host, the own-server form with a CA file
 * and an error, the form of the first administrator, the form of a new password, and the first sign-in after a
 * confirmation that holds only for this run.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class SignInShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private fun filled() =
        SignInState().apply {
            choose(Kind.Own)
            server = SERVER
            user = "alex@example.test"
            password = "correct horse battery"
            caFile = CaChoice("company-ca.pem", "/files/config/certificates/ca-0123456789abcdef.pem")
        }

    private fun shoot(
        state: SignInState,
        name: String,
        held: Boolean = false,
        cancel: Boolean = false,
        capture: Boolean = true,
    ) {
        val theme = themes().first { it.key == key }
        compose.setContent {
            NgTeamsTheme(theme) {
                SignInScreen(
                    state = state,
                    signIns = FakeSignIns(),
                    keepCa = { error("no pick in a shot") },
                    onSignIn = {},
                    onCancel = if (cancel) ({}) else null,
                    held = held,
                )
            }
        }
        if (capture) compose.onNodeWithTag("sign-in").captureRoboImage("src/test/screenshots/${name}_$key.png")
    }

    @Test
    fun signIn() {
        val state = filled().apply { say(Said(text = "The user name or password isn't right.")) }
        shoot(state, "sign-in", cancel = true)
        compose.onNodeWithText("company-ca.pem").assertIsDisplayed()
    }

    @Test
    fun microsoft() {
        val state =
            SignInState().apply {
                account = "federated@example.test"
                say(Said(res = R.string.ms_host_refused, arg = "idp.example.test"))
            }
        shoot(state, "sign-in-microsoft", cancel = true)
        compose.onNodeWithText("Microsoft 365").assertIsDisplayed()
    }

    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun microsoftHostDialog() {
        val state = SignInState().apply { account = "federated@example.test" }
        val signIns = FakeSignIns().apply { microsoftEnds += MicrosoftSignInEnd.HostRefused("idp.example.test") }
        runBlocking { state.submit(signIns) }
        shoot(state, "sign-in-microsoft", cancel = true, capture = false)
        compose.onNodeWithTag("ms-host-dialog").assertIsDisplayed()
        captureScreenRoboImage("src/test/screenshots/sign-in-ms-host_$key.png")
    }

    @Test
    fun firstAdministrator() {
        val state = filled()
        runBlocking { state.submit(FakeSignIns(OwnSignInEnd.NeedsAdmin(codeRequired = true))) }
        state.displayName = "Alex Example"
        shoot(state, "sign-in-setup")
        compose.onNodeWithText("Create the administrator account").assertIsDisplayed()
    }

    @Test
    fun newPassword() {
        val state = filled()
        runBlocking { state.submit(FakeSignIns(OwnSignInEnd.MustChangePassword)) }
        state.say(Said(text = "Choose a password that isn't the current one."))
        shoot(state, "sign-in-new-password")
        compose.onNodeWithText("Choose a new password").assertIsDisplayed()
    }

    @Test
    fun heldChoices() {
        shoot(SignInState(), "sign-in-held", held = true)
        compose
            .onNodeWithText("Your settings file could not be read: your choices hold until the app closes")
            .assertIsDisplayed()
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
