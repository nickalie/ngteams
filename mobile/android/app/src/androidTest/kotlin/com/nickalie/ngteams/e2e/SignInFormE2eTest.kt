package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

private const val SECRET = "a typed secret"
private const val NO_FILE = "No file chosen"

/**
 * The controls of the first sign-in form: "Show password", and "Choose file" and "Remove file" of the certificate
 * authority field with a PEM file, a file that is not a PEM file and a file over the limit of 1 MiB. Each stores
 * nothing, so the first sign-in stays for the classes after it.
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
        compose.onNodeWithTag("sign-in-ca-clear").assertIsDisplayed()
        val copies = File(targetFiles(), "config/certificates").listFiles().orEmpty()
        assertTrue(copies.any { it.name.startsWith("ca-") && it.name.endsWith(".pem") })

        compose.onNodeWithTag("sign-in-ca-clear").performClick()
        compose.waitForText(NO_FILE)
        compose.onNodeWithTag("sign-in-ca-clear").assertDoesNotExist()
        compose.onNodeWithText("picked-ca.pem").assertDoesNotExist()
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
        compose.send()

        compose.waitForText("holds no PEM certificate", substring = true)
        compose.onNodeWithTag("accounts").assertDoesNotExist()
    }

    private fun targetFiles(): File = InstrumentationRegistry.getInstrumentation().targetContext.filesDir
}
