package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Two accounts of the own server: the first sign-in shows the account, "+" on the rail adds the second, and a tap on
 * the first one's avatar shows it again. [RelaunchE2eTest] goes on from here in a new process.
 */
@RunWith(AndroidJUnit4::class)
class TwoAccountsE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun twoAccountsSignInAndTheRailSwitchesBetweenThem() {
        compose.signIn(Harness.user, "Alex Example")
        compose.onNodeWithTag("account-name").assertIsDisplayed()
        compose.onNodeWithText("Alex Example").assertIsDisplayed()

        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-cancel")
        compose.signIn(Harness.peer, "Sam Example")
        compose.onNodeWithTag("account-name").assertIsDisplayed()

        compose.onNodeWithTag("rail-account-0").performClick()
        compose.waitForText("Alex Example")
        compose.onNodeWithTag("rail-account-1").assertIsDisplayed()

        val accounts = runBlocking { facade().accounts() }
        assertEquals(listOf(Harness.user, Harness.peer), accounts.map { it.upn })
    }
}
