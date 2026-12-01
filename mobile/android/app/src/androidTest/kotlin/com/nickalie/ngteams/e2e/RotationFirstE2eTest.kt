package com.nickalie.ngteams.e2e

import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.nickalie.ngteams.MainActivity
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** A rotation (a new activity) on the first sign-in keeps what the user typed and picked. It stores nothing. */
@RunWith(AndroidJUnit4::class)
class RotationFirstE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @After
    fun nothingIsStored() {
        assertEquals(emptyList<Any>(), runBlocking { facade().accounts() })
    }

    @Test
    fun aRotationKeepsTheTypedValuesOfTheFirstSignIn() {
        compose.waitForTag("sign-in-server")
        compose.type("server", Harness.ownOrigin)
        compose.pickCa(Harness.caPem, "rotation-ca.pem")
        compose.type("user", Harness.user)
        compose.type("password", Harness.password)
        compose.shot("rotation-first-before")
        compose.activityRule.scenario.recreate()
        compose.waitForTag("sign-in-server")
        compose.shot("rotation-first-after")
        compose.onNodeWithTag("sign-in-server").assertTextContains(Harness.ownOrigin)
        compose.onNodeWithTag("sign-in-user").assertTextContains(Harness.user)
        compose.onNodeWithTag("sign-in-password").assertTextContains(Harness.password)
        compose.waitForText("rotation-ca.pem")
    }
}
