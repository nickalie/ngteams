package com.nickalie.ngteams.e2e

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

private const val SECRET = "a typed secret"
private const val WAIT_MS = 5_000L
private const val NO_FILE = "No file chosen"

/**
 * The controls of the first sign-in form: "Show password", and "Choose file" and "Remove file" of the certificate
 * authority field with a PEM file, a file that is not a PEM file and a file over the limit of 1 MiB. A short file name
 * shows in full, a long one shortened. The error of a sign-in shows above the keyboard. Each stores nothing, so the
 * first sign-in stays for the classes after it.
 */
@RunWith(AndroidJUnit4::class)
class SignInFormE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @After
    fun nothingIsStored() {
        assertEquals(emptyList<Any>(), runBlocking { facade().accounts() })
    }

    @Test
    fun showPasswordTogglesAndKeepsTheTypedPassword() {
        compose.waitForTag("sign-in-server")
        compose.type("password", SECRET)
        compose.onNodeWithTag("sign-in-password-show").performScrollTo().assertIsOff()

        compose.onNodeWithTag("sign-in-password-show").performClick()
        compose.onNodeWithTag("sign-in-password-show").assertIsOn()
        compose.onNodeWithTag("sign-in-password").assertTextContains(SECRET)
        compose.onNodeWithTag("sign-in-password-show").performClick()
        compose.onNodeWithTag("sign-in-password-show").assertIsOff()
        compose.onNodeWithTag("sign-in-password").assertTextContains(SECRET)
    }

    @Test
    fun aPickedCaFileShowsAndRemoveFileClearsIt() {
        compose.waitForTag("sign-in-server")
        compose.onNodeWithText(NO_FILE).assertIsDisplayed()
        compose.onNodeWithTag("sign-in-ca-clear").assertDoesNotExist()

        compose.pickCa(Harness.caPem, "picked-ca.pem")
        compose.shot("ca-picked")
        assertFalse("a short name shows in full", compose.caNameShortened())
        compose.onNodeWithTag("sign-in-ca-clear").assertIsDisplayed()
        val copies = File(targetFiles(), "config/certificates").listFiles().orEmpty()
        assertTrue(copies.any { it.name.startsWith("ca-") && it.name.endsWith(".pem") })

        compose.onNodeWithTag("sign-in-ca-clear").performClick()
        compose.waitForText(NO_FILE)
        compose.onNodeWithTag("sign-in-ca-clear").assertDoesNotExist()
        compose.onNodeWithText("picked-ca.pem").assertDoesNotExist()
    }

    @Test
    fun aLongCaFileNameIsShortenedInTheMiddle() {
        compose.waitForTag("sign-in-server")
        compose.pickCa(Harness.caPem, "a-certificate-authority-of-a-server-with-a-very-long-file-name.pem")
        compose.shot("ca-long-name")
        assertTrue("a name that does not fit is shortened", compose.caNameShortened())
    }

    @Test
    fun aFileOverTheLimitIsRefusedAndNoFileIsChosen() {
        compose.waitForTag("sign-in-server")
        compose.pickFile(ByteArray((1 shl 20) + 1) { 'A'.code.toByte() }, "huge.pem")

        compose.waitForText("That file is too large for a certificate authority file.")
        compose.onNodeWithText(NO_FILE).assertIsDisplayed()
        compose.onNodeWithText("huge.pem").assertDoesNotExist()
    }

    @Test
    fun aFileThatIsNotPemStopsTheSignInWithAProblem() {
        compose.waitForTag("sign-in-server")
        compose.type("server", Harness.ownOrigin)
        compose.pickFile("not a certificate\n".toByteArray(), "notes.txt")
        compose.waitForText("notes.txt")
        compose.type("user", Harness.user)
        compose.type("password", Harness.password)
        compose.onNodeWithTag("sign-in-password").performClick()
        compose.send()

        compose.waitForText("isn't a certificate authority file (PEM)", substring = true)
        compose.onNodeWithText("accounts.toml", substring = true).assertDoesNotExist()
        compose.onNodeWithTag("accounts").assertDoesNotExist()
        compose.waitUntil(WAIT_MS) { statusAboveKeyboard() }
        compose.shot("ca-not-pem")
    }

    /** The status line of the form ends above the keyboard and the navigation bar. */
    private fun statusAboveKeyboard(): Boolean {
        val bottom =
            compose
                .onNodeWithTag("sign-in-status")
                .fetchSemanticsNode()
                .boundsInWindow.bottom
        var visible = 0
        compose.activityRule.scenario.onActivity { activity ->
            val root = activity.window.decorView
            val below = WindowInsetsCompat.Type.ime() or WindowInsetsCompat.Type.navigationBars()
            val covered = ViewCompat.getRootWindowInsets(root)?.getInsets(below)?.bottom ?: 0
            visible = root.height - covered
        }
        return bottom <= visible
    }

    private fun targetFiles(): File = InstrumentationRegistry.getInstrumentation().targetContext.filesDir
}

/** The name in the CA field does not fit, so the field shows it shortened. */
private fun ComposeTestRule.caNameShortened(): Boolean {
    val layouts = mutableListOf<TextLayoutResult>()
    onNodeWithTag("sign-in-ca-name").performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
    val layout = layouts.single()
    return layout.hasVisualOverflow || layout.isLineEllipsized(0)
}
