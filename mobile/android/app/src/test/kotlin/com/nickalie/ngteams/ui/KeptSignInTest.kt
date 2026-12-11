package com.nickalie.ngteams.ui

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.AnnotatedString
import androidx.lifecycle.SavedStateHandle
import com.nickalie.ngteams.Accounts
import com.nickalie.ngteams.core.ffi.OwnSignInEnd
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.signin.CaChoice
import com.nickalie.ngteams.ui.signin.KeptSignIn
import com.nickalie.ngteams.ui.signin.Kind
import com.nickalie.ngteams.ui.signin.Stage
import com.nickalie.ngteams.ui.signin.choose
import com.nickalie.ngteams.ui.theme.LIGHT_KEY
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val PASSWORD = "correct horse battery"

/** The sign-in over a new activity (the same process) and over a new process. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class KeptSignInTest {
    @get:Rule
    val compose = createComposeRule()

    private val alex = account("alex@example.test", "Alex Example")
    private val sam = account("sam@example.test", "Sam Example")

    private fun restoring(
        set: FakeAccountSet,
        signIns: FakeSignIns = FakeSignIns(),
    ): StateRestorationTester {
        val theme = themes().first { it.key == LIGHT_KEY }
        val tester = StateRestorationTester(compose)
        tester.setContent {
            NgTeamsTheme(theme) { Accounts(set, signIns, keepCa = { CaChoice("picked-ca.pem", "/ca.pem") }) }
        }
        compose.waitForIdle()
        return tester
    }

    private fun type(
        field: String,
        text: String,
    ) {
        compose.ownServer()
        compose.onNodeWithTag("sign-in-$field").performScrollTo().performTextReplacement(text)
    }

    @Test
    fun aNewActivityKeepsTheFirstSignInWithItsValues() {
        val tester = restoring(FakeAccountSet())
        type("server", SERVER)
        type("user", sam.upn)
        type("password", PASSWORD)

        tester.emulateSavedInstanceStateRestore()
        compose.waitForIdle()

        compose.onNodeWithTag("sign-in-server").assertTextContains(SERVER)
        compose.onNodeWithTag("sign-in-user").assertTextContains(sam.upn)
        compose.onNodeWithTag("sign-in-password").assertTextContains(PASSWORD)
    }

    @Test
    fun aNewActivityKeepsALaterSignInAndANewOneStartsEmpty() {
        val tester = restoring(FakeAccountSet(alex))
        compose.onNodeWithTag("rail-add-account").performClick()
        type("user", sam.upn)

        tester.emulateSavedInstanceStateRestore()
        compose.waitForIdle()
        compose.onNodeWithTag("sign-in-user").assertTextContains(sam.upn)

        compose.onNodeWithTag("sign-in-cancel").performScrollTo().performClick()
        compose.onNodeWithText("Alex Example").assertExists()
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.ownServer()
        compose
            .onNodeWithTag("sign-in-user")
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.EditableText, AnnotatedString("")))
    }

    @Test
    fun aNewActivityKeepsTheSignInAgainAndTheNewPasswordForm() {
        val signIns = FakeSignIns(OwnSignInEnd.MustChangePassword, OwnSignInEnd.Signed(alex))
        val tester = restoring(FakeAccountSet(alex), signIns)
        compose.onNodeWithTag("rail-status").performClick()
        compose.onNodeWithTag("account-menu-sign-out").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("account-sign-in").performClick()
        type("password", PASSWORD)
        compose.onNodeWithTag("sign-in-send").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Choose a new password").assertExists()

        tester.emulateSavedInstanceStateRestore()
        compose.waitForIdle()

        compose.onNodeWithText("Choose a new password").assertExists()
        type("new-password", "a new password")
        type("confirm", "a new password")
        compose.onNodeWithTag("sign-in-send").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(
            "changePassword ${alex.id} $SERVER ${alex.upn} $PASSWORD a new password",
            signIns.calls.last(),
        )
    }

    @Test
    fun aNewActivityKeepsTheShownAccount() {
        val tester = restoring(FakeAccountSet(alex, sam))
        compose.onNodeWithTag("rail-account-1").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("account-name").assertTextContains("Sam Example")

        tester.emulateSavedInstanceStateRestore()
        compose.waitForIdle()

        compose.onNodeWithTag("account-name").assertTextContains("Sam Example")
    }

    @Test
    fun aSignInThatEndsAfterANewActivityShowsItsAccount() {
        val set = FakeAccountSet()
        val signIns = FakeSignIns(OwnSignInEnd.Signed(sam)).apply { held = CompletableDeferred() }
        val tester = restoring(set, signIns)
        type("server", SERVER)
        type("user", sam.upn)
        type("password", PASSWORD)
        compose.onNodeWithTag("sign-in-send").performScrollTo().performClick()
        compose.waitForIdle()

        tester.emulateSavedInstanceStateRestore()
        compose.waitForIdle()
        set.accounts += sam
        signIns.held?.complete(Unit)
        compose.waitForIdle()

        compose.onNodeWithTag("sign-in").assertDoesNotExist()
        compose.onNodeWithTag("account-name").assertTextContains("Sam Example")
    }

    @Test
    fun aNewProcessGetsTheFieldsButNoSecret() =
        runTest {
            val first = KeptSignIn(SavedStateHandle())
            val form = first.form(3, null)
            assertSame(form, first.form(3, null))
            form.choose(Kind.Own)
            form.server = SERVER
            form.user = sam.upn
            form.password = PASSWORD
            form.caFile = CaChoice("picked-ca.pem", "/ca.pem")
            form.displayName = "Sam Example"
            form.code = "a setup code"
            val signIns = FakeSignIns().apply { needsAdmin = true }
            form.serverEntered(signIns)
            assertEquals(Stage.Setup(codeRequired = true), form.stage)

            val restored = KeptSignIn(SavedStateHandle(mapOf("sign-in" to first.saved()))).form(3, null)
            assertNotSame(form, restored)
            assertEquals(Stage.Setup(codeRequired = true), restored.stage)
            assertEquals(SERVER, restored.server)
            assertEquals(sam.upn, restored.user)
            assertEquals(CaChoice("picked-ca.pem", "/ca.pem"), restored.caFile)
            assertEquals("Sam Example", restored.displayName)
            assertEquals("", restored.password)
            assertEquals("", restored.code)

            val other = KeptSignIn(SavedStateHandle(mapOf("sign-in" to first.saved()))).form(4, null)
            assertEquals("", other.server)
            first.drop()
            assertNull(first.saved().keySet().firstOrNull())
        }

    @Test
    fun aNewProcessShowsTheSignInFormForTheNewPasswordForm() =
        runTest {
            val first = KeptSignIn(SavedStateHandle())
            val form = first.form(0, alex)
            form.password = PASSWORD
            form.submit(FakeSignIns(OwnSignInEnd.MustChangePassword))
            assertEquals(Stage.NewPassword, form.stage)

            val restored = KeptSignIn(SavedStateHandle(mapOf("sign-in" to first.saved()))).form(0, alex)
            assertEquals(Stage.SignIn, restored.stage)
            assertEquals(alex.upn, restored.user)
            assertEquals("", KeptSignIn(SavedStateHandle(mapOf("sign-in" to first.saved()))).form(0, null).user)
        }
}
