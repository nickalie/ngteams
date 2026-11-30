package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.accounts.AccountActions
import com.nickalie.ngteams.ui.accounts.AccountsScreen
import com.nickalie.ngteams.ui.accounts.RunEnd
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * The accounts in each theme of the desktop: the rail with three accounts (one of them signed out) and the shown
 * account, its account menu, and the shown account signed out.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class AccountsShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private val alex = account("alex@example.test", "Alex Example")
    private val sam = account("sam@example.test", "Sam Example")
    private val root = account("root@example.test", null)
    private val accounts = listOf(alex, sam, root)

    private fun show(
        shown: AccountInfo,
        end: RunEnd? = null,
    ) {
        val theme = themes().first { it.key == key }
        compose.setContent {
            NgTeamsTheme(theme) {
                AccountsScreen(
                    accounts = accounts,
                    shown = shown,
                    end = end,
                    signedOut = { it == sam.id },
                    actions = AccountActions({}, {}, {}, {}, {}),
                )
            }
        }
    }

    @Test
    fun rail() {
        show(alex)
        compose.onNodeWithTag("account-name").assertIsDisplayed()
        compose.onNodeWithTag("accounts").captureRoboImage("src/test/screenshots/accounts_$key.png")
    }

    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun accountMenu() {
        show(alex)
        compose.onNodeWithTag("rail-status").performClick()
        compose.onNodeWithTag("account-menu-remove").assertIsDisplayed()
        captureScreenRoboImage("src/test/screenshots/account-menu_$key.png")
    }

    @Test
    fun signedOut() {
        show(sam, RunEnd.SignedOut)
        compose.onNodeWithTag("account-signed-out").assertIsDisplayed()
        compose.onNodeWithTag("accounts").captureRoboImage("src/test/screenshots/accounts-signed-out_$key.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
