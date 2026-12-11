package com.nickalie.ngteams.ui

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import com.github.takahirom.roborazzi.RobolectricDeviceQualifiers
import com.github.takahirom.roborazzi.captureRoboImage
import com.nickalie.ngteams.DESKTOP_THEME_KEYS
import com.nickalie.ngteams.core.ffi.themes
import com.nickalie.ngteams.ui.accounts.AccountActions
import com.nickalie.ngteams.ui.accounts.AccountsScreen
import com.nickalie.ngteams.ui.accounts.PaneTab
import com.nickalie.ngteams.ui.chats.ChatScreen
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.channelTarget
import com.nickalie.ngteams.ui.chats.threadTarget
import com.nickalie.ngteams.ui.theme.NgTeamsTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * Teams and channels in each theme of the desktop: the teams list beside the rail (an unread channel, a private and a
 * shared one, an archived team, "See all channels" and the hidden teams open), a channel's posts with a post's replies
 * summed up, a post's thread, and the mention picker of a channel with the channel and its team.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = RobolectricDeviceQualifiers.Pixel7, sdk = [36])
class TeamsShotTest(
    private val key: String,
) {
    @get:Rule
    val compose = createComposeRule()

    private val theme = themes().first { it.key == key }

    @Test
    fun teamsList() {
        val alex = account("alex@example.test", "Alex Example")
        val live = LiveAccount(FakeChatSource())
        compose.setContent {
            NgTeamsTheme(theme) {
                AccountsScreen(
                    accounts = listOf(alex),
                    shown = alex,
                    end = null,
                    signedOut = { false },
                    actions = AccountActions({}, {}, {}, {}, {}),
                    live = { live },
                    tab = PaneTab.TEAMS,
                )
            }
        }
        compose.waitForIdle()
        compose.onNodeWithTag("hidden-teams").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Old Project").assertIsDisplayed()
        compose.onNodeWithTag("accounts").captureRoboImage("src/test/screenshots/teams_$key.png")
    }

    private fun open(target: String) {
        val live = LiveAccount(FakeChatSource())
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, target, onBack = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("post")).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test
    fun channel() {
        open(channelTarget(CHANNEL))
        compose.onNodeWithTag("replies-101").assertIsDisplayed()
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/channel_$key.png")
    }

    @Test
    fun thread() {
        open(threadTarget(CHANNEL, "101"))
        compose.onNodeWithText("Me too.").assertIsDisplayed()
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/thread_$key.png")
    }

    @Test
    fun channelMentionPicker() {
        val view = FakeChatView(CHANNEL, channelPage())
        view.candidates = listOf(candidate("Sam Example")) + placeCandidates()
        val live = LiveAccount(FakeChatSource(views = mapOf(channelTarget(CHANNEL) to view)))
        compose.setContent { NgTeamsTheme(theme) { ChatScreen(live, channelTarget(CHANNEL), onBack = {}) } }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("post")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("composer-text").performTextReplacement("Look @")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodes(hasTestTag("mention-candidate-2")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("chat").captureRoboImage("src/test/screenshots/channel-mention_$key.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun keys(): List<Array<Any>> = DESKTOP_THEME_KEYS.map { arrayOf(it) }
    }
}
