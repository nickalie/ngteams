package com.nickalie.ngteams.ui.accounts

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.ui.chats.ChatListPane
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.NEW_CHAT
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.teams.TeamsPane
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

/**
 * The pane of an account that runs ([live]): its chat list with "New message", or its teams ([tab]), with the tabs Chat
 * and Teams under them, as the phone's Teams has them; [problem] says that the last account action was not done.
 */
@Composable
internal fun RunningPane(
    live: LiveAccount,
    problem: Boolean,
    onOpenChat: (String) -> Unit,
    tab: PaneTab,
    onTab: (PaneTab) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Column(modifier = modifier.testTag("account-pane")) {
        Box(modifier = Modifier.weight(1f)) {
            when (tab) {
                PaneTab.CHAT -> {
                    ChatListPane(live, onOpenChat, Modifier.fillMaxSize())
                    NewChatButton({ onOpenChat(NEW_CHAT) }, Modifier.align(Alignment.BottomEnd).padding(16.dp))
                }

                PaneTab.TEAMS -> {
                    TeamsPane(live, onOpenChat, Modifier.fillMaxSize())
                }
            }
        }
        if (problem) {
            Text(
                text = stringResource(R.string.account_not_done),
                color = colors.error,
                modifier = Modifier.padding(16.dp).testTag("account-problem"),
            )
        }
        HorizontalDivider(color = colors.outline)
        PaneTabs(tab, onTab)
    }
}

/** The tabs under the lists, as the phone's Teams has them: Chat and Teams, the chosen one in the brand colour. */
@Composable
private fun PaneTabs(
    tab: PaneTab,
    onTab: (PaneTab) -> Unit,
) {
    Row(modifier = Modifier.fillMaxWidth().testTag("pane-tabs")) {
        PaneTabButton(Glyphs.Chat, R.string.chats_title, tab == PaneTab.CHAT, "tab-chat") { onTab(PaneTab.CHAT) }
        PaneTabButton(Glyphs.UsersRound, R.string.teams_title, tab == PaneTab.TEAMS, "tab-teams") {
            onTab(PaneTab.TEAMS)
        }
    }
}

@Composable
private fun RowScope.PaneTabButton(
    glyph: ImageVector,
    words: Int,
    chosen: Boolean,
    tag: String,
    onClick: () -> Unit,
) {
    val tint = if (chosen) MaterialTheme.colorScheme.primary else LocalTeamsPalette.current.mutedForeground
    Column(
        modifier =
            Modifier
                .weight(1f)
                .clickable(onClick = onClick)
                .padding(vertical = 6.dp)
                .semantics { selected = chosen }
                .testTag(tag),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(glyph, contentDescription = null, tint = tint, modifier = Modifier.size(22.dp))
        Text(
            text = stringResource(words),
            style = MaterialTheme.typography.labelSmall,
            color = tint,
            fontWeight = if (chosen) FontWeight.SemiBold else FontWeight.Normal,
        )
    }
}
