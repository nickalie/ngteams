package com.nickalie.ngteams.e2e

import android.os.SystemClock
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontWeight
import androidx.test.ext.junit.rules.ActivityScenarioRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.nickalie.ngteams.MainActivity
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters
import java.io.File

/** The teams load, a post arrives and a read goes out on the emulator: a catch-up can take some seconds. */
internal const val TEAMS_MILLIS = 60_000L

/** The harness's teams and channels (`examples/android_e2e_harness.rs`). */
private const val TEAM = "Made-up Team"
private const val OTHER_TEAM = "Made-up Other Team"
private const val QUIET_TEAM = "Made-up Quiet Team"
private const val CHANNEL = "Plans"
private const val PRIVATE = "Made-up Private"
private const val LATER = "Made-up Later"
private const val REPLY = "A made-up reply from the harness"

private const val CHANNEL_DRAFT = "A made-up draft of Plans"
private const val THREAD_DRAFT = "A made-up draft of the thread"

/**
 * The Teams tab and its channels against the harness's teams, as a user goes through them: the order of the teams,
 * the hidden team and the hidden channel, "See all channels", a private channel's lock, a fold, the unread mark of a
 * new post until the channel shows, a reply count that grows live, the drafts of a channel and of a thread over
 * "Back" and a rotation, the Chat tab beside the Teams tab, a mention of a person and of the team from a channel's
 * picker, and the new screens in the light, dark and high-contrast themes.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class TeamsScenariosE2eTest {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun a_theListShowsTheTeamsInOrderAndKeepsWhatTheUserHidApart() {
        compose.showTeams()
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(teamNamed(OTHER_TEAM)) }
        check(compose.top(teamNamed(TEAM)) < compose.top(teamNamed(OTHER_TEAM))) {
            "$OTHER_TEAM shows above $TEAM"
        }
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(channelNamed(PRIVATE)) }
        check(compose.exists(hasTestTag("channel-private") and hasAnyAncestor(channelRow(PRIVATE)))) {
            "$PRIVATE has no lock"
        }
        check(!compose.exists(channelNamed(LATER))) { "the hidden channel $LATER shows" }
        check(!compose.exists(teamNamed(QUIET_TEAM))) { "the hidden team $QUIET_TEAM shows" }
        compose.shot("teams-list")

        val seeAll = hasTestTag("see-all-channels") and hasText("See all channels (1)")
        compose.scrollToRow(seeAll)
        compose.onAllNodes(seeAll, useUnmergedTree = true)[0].performClick()
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(channelNamed(LATER)) }
        compose.shot("teams-all-channels")
        val fewer = hasTestTag("see-all-channels") and hasText("Show fewer channels")
        compose.onAllNodes(fewer, useUnmergedTree = true)[0].performClick()
        compose.waitUntil(TEAMS_MILLIS) { !compose.exists(channelNamed(LATER)) }

        val hidden = hasTestTag("hidden-teams")
        compose.scrollToRow(hidden)
        check(compose.top(teamNamed(OTHER_TEAM)) < compose.top(hidden)) { "\"Hidden teams\" shows above a team" }
        compose.onNodeWithTag("hidden-teams").performClick()
        compose.scrollToRow(teamNamed(QUIET_TEAM))
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(teamNamed(QUIET_TEAM)) }
        check(compose.top(hidden) < compose.top(teamNamed(QUIET_TEAM))) { "$QUIET_TEAM is not under \"Hidden teams\"" }
        compose.shot("teams-hidden")
        compose.onNodeWithTag("hidden-teams").performClick()
        compose.waitUntil(TEAMS_MILLIS) { !compose.exists(teamNamed(QUIET_TEAM)) }

        compose.scrollToRow(teamNamed(TEAM))
        compose.onAllNodes(teamRow(TEAM), useUnmergedTree = true)[0].performClick()
        compose.waitUntil(TEAMS_MILLIS) { !compose.exists(channelNamed(CHANNEL)) }
        compose.onAllNodes(teamRow(TEAM), useUnmergedTree = true)[0].performClick()
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(channelNamed(CHANNEL)) }
    }

    @Test
    fun b_aNewPostMarksTheChannelUnreadUntilItShows() {
        compose.showTeams()
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(channelNamed(CHANNEL)) }
        compose.waitFor("$CHANNEL is read after the channel tests") { !compose.bold(channelNamed(CHANNEL)) }

        Harness.peerDoes("post A made-up post while the list shows")
        compose.waitFor("$CHANNEL and $TEAM become bold") {
            compose.bold(channelNamed(CHANNEL)) && compose.bold(teamNamed(TEAM))
        }
        compose.shot("teams-unread")

        compose.openTeamChannel(CHANNEL)
        compose.waitUntil(TEAMS_MILLIS) { compose.inChat("A made-up post while the list shows") }
        compose.leaveAtTheNewestPost()
        compose.waitFor("$CHANNEL and $TEAM are not bold after the channel showed") {
            !compose.bold(channelNamed(CHANNEL)) && !compose.bold(teamNamed(TEAM))
        }

        Harness.peerDoes("reply A made-up second reply")
        compose.waitFor("a new reply makes $CHANNEL bold") { compose.bold(channelNamed(CHANNEL)) }
        compose.shot("teams-unread-reply")
        compose.openTeamChannel(CHANNEL)
        // the harness's reply, the reply from the box of ChannelsE2eTest and this one
        val three = hasText("3 replies")
        compose.waitFor("the post shows 3 replies") {
            runCatching { compose.onNodeWithTag("chat-messages").performScrollToNode(three) }.isSuccess
        }
        compose.leaveAtTheNewestPost()
        compose.waitFor("$CHANNEL and $TEAM are not bold after the channel showed the reply") {
            !compose.bold(channelNamed(CHANNEL)) && !compose.bold(teamNamed(TEAM))
        }
        compose.shot("teams-read-reply")
    }

    @Test
    fun c_aChannelAndItsThreadKeepTheirOwnDraftsOverBackAndARotation() {
        compose.showTeams()
        compose.openTeamChannel(CHANNEL)
        compose.write(CHANNEL_DRAFT)
        compose.openThread()
        check(compose.boxText().isNullOrEmpty()) { "the thread shows the draft of the channel: ${compose.boxText()}" }
        compose.write(THREAD_DRAFT)

        compose.activityRule.scenario.recreate()
        compose.waitFor("the thread shows after a rotation") { compose.title("Thread") && compose.inChat(REPLY) }
        compose.holds(THREAD_DRAFT, "thread-draft-after-rotation")

        compose.onNodeWithTag("chat-back").performClick()
        compose.waitFor("\"Back\" shows $CHANNEL") { compose.title(CHANNEL) }
        compose.holds(CHANNEL_DRAFT, "channel-draft-after-thread")

        compose.activityRule.scenario.recreate()
        compose.waitFor("the channel shows after a rotation") { compose.title(CHANNEL) }
        compose.holds(CHANNEL_DRAFT, "channel-draft-after-rotation")

        compose.openThread()
        compose.holds(THREAD_DRAFT, "thread-draft-again")
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitFor("\"Back\" shows $CHANNEL") { compose.title(CHANNEL) }
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForTag("teams-list")

        compose.openTeamChannel(PRIVATE)
        check(compose.boxText().isNullOrEmpty()) { "$PRIVATE shows the draft of $CHANNEL: ${compose.boxText()}" }
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForTag("teams-list")
        compose.openTeamChannel(CHANNEL)
        compose.holds(CHANNEL_DRAFT, "channel-draft-after-other-channel")
        compose.write("")
        compose.openThread()
        compose.write("")
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitFor("\"Back\" shows $CHANNEL") { compose.title(CHANNEL) }
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForTag("teams-list")
    }

    @Test
    fun d_theChatTabStillWorksBesideTheTeamsTab() {
        compose.showTeams()
        compose.onNodeWithTag("tab-chat").performClick()
        compose.waitForTag("chat-rows")
        compose.openChatOf("Sam Example")
        Harness.peerDoes("send A made-up message beside the teams")
        compose.waitUntil(TEAMS_MILLIS) { compose.inChat("A made-up message beside the teams") }
        compose.closeChat()
        compose.waitForTag("chat-rows")
        compose.onNodeWithTag("tab-teams").performClick()
        compose.waitForTag("teams-list")
        compose.waitUntil(TEAMS_MILLIS) { compose.exists(channelNamed(CHANNEL)) }
        compose.onNodeWithTag("tab-chat").performClick()
        compose.waitForTag("chat-rows")
    }

    @Test
    fun e_thePickerListsThePeopleThenTheChannelThenTheTeam() {
        compose.showTeams()
        compose.openTeamChannel(CHANNEL)
        compose.write("Hi @")
        compose.waitFor("the picker offers the channel and the team") {
            compose.candidate(hasText("Notify everyone in this team")) != null
        }
        compose.shot("channel-picker-order")
        val person = checkNotNull(compose.candidate(hasText("Sam Example"))) { "the picker does not offer Sam" }
        val channel = checkNotNull(compose.candidate(hasText("Notify everyone in this channel")))
        val team = checkNotNull(compose.candidate(hasText("Notify everyone in this team")))
        check(person < channel && channel < team) { "the order is Sam $person, channel $channel, team $team" }

        compose.onNodeWithTag("mention-candidate-$person").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("a made-up person mention")
        compose.sendBox()
        Harness.peerDoes("seen-post-mention a made-up person mention")

        compose.write("Hi @team")
        compose.waitFor("the picker offers the team") {
            compose.candidate(hasText("Notify everyone in this team")) != null
        }
        val only = checkNotNull(compose.candidate(hasText("Notify everyone in this team")))
        compose.onNodeWithTag("mention-candidate-$only").performClick()
        compose.onNodeWithTag("composer-text").performTextInput("a made-up team mention")
        compose.sendBox()
        Harness.peerDoes("seen-team-mention a made-up team mention")
        compose.onNodeWithTag("chat-back").performClick()
        compose.waitForTag("teams-list")
    }

    @Test
    fun f_theNewScreensShowInTheLightDarkAndHighContrastThemes() {
        try {
            for (theme in listOf("light", "dark", "high-contrast")) {
                compose.useTheme(theme)
                compose.shotsOfTheNewScreens(theme)
            }
        } finally {
            shell("cmd uimode night no")
            compose.useTheme("light")
        }
    }

    @Test
    fun g_theProcessEndsInAThread() {
        compose.showTeams()
        compose.openTeamChannel(CHANNEL)
        compose.openThread()
        compose.write("A made-up draft that the process loses")
    }
}

/** A team's name in the list. */
internal fun teamNamed(name: String) = hasTestTag("team-name") and hasText(name)

/** The row of the team [name]. */
private fun teamRow(name: String) = hasTestTag("team-row") and hasAnyDescendant(hasText(name))

/** The row of the channel [name]. */
private fun channelRow(name: String) = hasTestTag("channel-row") and hasAnyDescendant(hasText(name))

/** A channel's name in the list. */
internal fun channelNamed(name: String) = hasTestTag("channel-name") and hasText(name)

/** Shows Alex's Teams tab, from either tab: a new activity keeps the tab that showed. */
internal fun ComposeTestRule.showTeams() {
    waitForTag("accounts")
    waitForShown("Alex Example")
    onNodeWithTag("tab-teams").performClick()
    waitForTag("teams-list")
    waitUntil(TEAMS_MILLIS) { exists(teamNamed(TEAM)) }
}

/** Opens the channel [name] of the shown Teams tab. */
internal fun ComposeTestRule.openTeamChannel(name: String) {
    scrollToRow(channelNamed(name))
    waitUntil(TEAMS_MILLIS) { exists(channelNamed(name)) }
    onAllNodes(channelRow(name), useUnmergedTree = true)[0].performClick()
    waitForTag("chat")
    waitForTag("composer-text")
    waitFor("the channel $name shows") { title(name) }
}

/** Opens the thread of the harness's post from the open channel. */
internal fun ComposeTestRule.openThread() {
    val replies = hasText("replies", substring = true) or hasText("1 reply")
    waitUntil(TEAMS_MILLIS) {
        runCatching { onNodeWithTag("chat-messages").performScrollToNode(replies) }.isSuccess
    }
    // a click action, not a touch: the keyboard of a draft can cover the summary
    val summary = hasClickAction() and hasAnyDescendant(replies)
    val nodes = onAllNodes(summary, useUnmergedTree = true)
    nodes[nodes.fetchSemanticsNodes().lastIndex].performSemanticsAction(SemanticsActions.OnClick)
    waitFor("the thread shows") { title("Thread") && inChat(REPLY) }
}

/**
 * Scrolls the open channel to its end, where a read goes, waits for the read, and goes back to the Teams tab.
 */
private fun ComposeTestRule.leaveAtTheNewestPost() {
    repeat(SWIPES) { onNodeWithTag("chat-messages").performTouchInput { swipeUp() } }
    waitForIdle()
    SystemClock.sleep(READ_MS)
    onNodeWithTag("chat-back").performClick()
    waitForTag("teams-list")
}

private const val SWIPES = 4

/** More than the app's wait before a read (`READ_DEBOUNCE_MS`). */
private const val READ_MS = 3_000L

/** Scrolls the list of the Teams tab to the row that [matcher] takes, if the list holds it. */
private fun ComposeTestRule.scrollToRow(matcher: SemanticsMatcher) {
    runCatching { onNodeWithTag("team-rows").performScrollToNode(matcher) }
}

/** Waits until [condition] holds, and fails with [what] if it never does. */
internal fun ComposeTestRule.waitFor(
    what: String,
    condition: () -> Boolean,
) {
    check(runCatching { waitUntil(TEAMS_MILLIS) { condition() } }.isSuccess) { "never: $what" }
}

/** The top of the first node that [matcher] takes, in the root's pixels. */
private fun ComposeTestRule.top(matcher: SemanticsMatcher): Float =
    onAllNodes(matcher, useUnmergedTree = true)
        .fetchSemanticsNodes()
        .firstOrNull()
        ?.positionInRoot
        ?.y ?: Float.POSITIVE_INFINITY

/** Whether the first text that [matcher] takes is drawn bold. */
internal fun ComposeTestRule.bold(matcher: SemanticsMatcher): Boolean {
    val node = onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().firstOrNull() ?: return false
    val layouts = mutableListOf<TextLayoutResult>()
    node.config
        .getOrNull(SemanticsActions.GetTextLayoutResult)
        ?.action
        ?.invoke(layouts)
    return layouts
        .firstOrNull()
        ?.layoutInput
        ?.style
        ?.fontWeight == FontWeight.Bold
}

/** The index of the first mention candidate that shows what [matcher] takes, or null. */
private fun ComposeTestRule.candidate(matcher: SemanticsMatcher): Int? =
    (0 until MAX_CANDIDATES).firstOrNull { index ->
        exists(
            (hasTestTag("mention-candidate-$index") and hasAnyDescendant(matcher)) or
                (matcher and hasAnyAncestor(hasTestTag("mention-candidate-$index"))),
        )
    }

private const val MAX_CANDIDATES = 12

/**
 * Shows the app in [theme]: "light" and "dark" follow the night mode of the system, "high-contrast" is the theme of
 * the settings file. A new activity reads the theme again.
 */
private fun AndroidComposeTestRule<ActivityScenarioRule<MainActivity>, MainActivity>.useTheme(theme: String) {
    val settings = File(InstrumentationRegistry.getInstrumentation().targetContext.filesDir, "data/settings.toml")
    val kept =
        settings
            .takeIf { it.exists() }
            ?.readLines()
            .orEmpty()
            .filterNot { it.startsWith("follow_system_theme") || it.startsWith("theme ") || it.startsWith("theme=") }
    val fixed =
        if (theme == "high-contrast") {
            listOf("follow_system_theme = false", "theme = \"high-contrast\"")
        } else {
            listOf("follow_system_theme = true")
        }
    settings.parentFile?.mkdirs()
    settings.writeText((fixed + kept).joinToString("\n", postfix = "\n"))
    shell(if (theme == "dark") "cmd uimode night yes" else "cmd uimode night no")
    activityRule.scenario.recreate()
    waitForTag("accounts")
}

/** Takes a shot of the Teams tab, a channel, its mention picker and a thread, each named with [theme]. */
private fun ComposeTestRule.shotsOfTheNewScreens(theme: String) {
    showTeams()
    waitUntil(TEAMS_MILLIS) { exists(channelNamed(CHANNEL)) }
    shot("teams-$theme")
    openTeamChannel(CHANNEL)
    shot("channel-$theme")
    write("@")
    waitUntil(TEAMS_MILLIS) { exists(hasTestTag("mention-candidate-0")) }
    shot("channel-mention-$theme")
    write("")
    openThread()
    shot("thread-$theme")
    onNodeWithTag("chat-back").performClick()
    waitFor("\"Back\" shows $CHANNEL") { title(CHANNEL) }
    onNodeWithTag("chat-back").performClick()
    waitForTag("teams-list")
}
