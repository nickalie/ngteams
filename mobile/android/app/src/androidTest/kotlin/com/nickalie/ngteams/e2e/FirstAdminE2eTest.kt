package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val SETUP_TITLE = "Create the administrator account"
private const val ADMIN = "root@example.test"
private const val ADMIN_NAME = "Root Example"

/**
 * A new server: its address in the sign-in form shows the form of the first administrator, as on the desktop. The
 * setup code of the harness creates the administrator, which then signs in as a third account.
 */
@RunWith(AndroidJUnit4::class)
class FirstAdminE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun theFirstAdministratorOfANewServerIsCreatedAndSignsIn() {
        compose.waitForTag("accounts")
        compose.onNodeWithTag("rail-add-account").performClick()
        compose.waitForTag("sign-in-server")
        compose.type("server", Harness.newOrigin)
        compose.pickCa(Harness.newCaPem, "new-server-ca.pem")
        compose.type("user", ADMIN)
        compose.waitForIdle()
        // the address asks the server when the focus leaves it; else the sign-in asks it first
        if (compose.onAllNodesWithText(SETUP_TITLE).fetchSemanticsNodes().isEmpty()) {
            compose.type("password", Harness.password)
            compose.send()
        }
        compose.waitForText(SETUP_TITLE)
        compose.onNodeWithText("Server: ${Harness.newOrigin}").assertIsDisplayed()

        compose.type("code", Harness.setupCode)
        compose.type("user", ADMIN)
        compose.type("display-name", ADMIN_NAME)
        compose.type("new-password", Harness.password)
        compose.type("confirm", Harness.password)
        compose.send()

        compose.waitForTag("accounts")
        compose.waitForText(ADMIN_NAME)
        compose.onNodeWithTag("account-pane").assertIsDisplayed()
        compose.onNodeWithTag("rail-account-2").assertDoesNotExist()
        compose.onNodeWithTag("rail-account-1").assertIsDisplayed()
    }
}
