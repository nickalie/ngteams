package com.nickalie.ngteams.ui.teams

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.ChannelRow
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.TeamList
import com.nickalie.ngteams.core.ffi.TeamRow
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.channelTarget
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

private val ListHeaderHeight = 48.dp
private val TeamHeight = 52.dp
private val ChannelHeight = 44.dp
private val TeamFaceSize = 32.dp

/** How far a channel's name is set in: under its team's name, past the team's fold mark and face. */
private val ChannelIndent = 72.dp

/**
 * The teams of [live], as the desktop's "Teams and channels" list shows them: each team with its face (its picture
 * once read), its name (bold while a channel has something unread) and its fold mark; under an open team its
 * channels, the general one first, each bold while unread, with Teams' lock for a private one and the people of a
 * shared one; "See all channels" shows the channels that are not in the account's list. The teams that the account hid
 * come last, under "Hidden teams", folded. A channel opens its posts ([onOpen] gets its target). It reads the list
 * again with each change of the account and each time it shows.
 */
@Composable
fun TeamsPane(
    live: LiveAccount,
    onOpen: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var list: TeamList? by remember(live) { mutableStateOf(null) }
    var resumed by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resumed += 1 }
    LaunchedEffect(live, live.revision, resumed) {
        try {
            list = live.source.teams()
        } catch (_: MobileException) {
            // the engine stopped: the rows shown stay until the run ends
        }
    }
    val folds = rememberSaveable(live) { mutableStateOf(setOf<String>()) }
    Column(modifier = modifier.fillMaxSize().testTag("teams-list")) {
        Box(
            modifier = Modifier.fillMaxWidth().height(ListHeaderHeight).padding(horizontal = 16.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            Text(
                text = stringResource(R.string.teams_title),
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onBackground,
            )
        }
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        val shown = list ?: return@Column
        val note = shown.note
        if (note != null) {
            Note(note)
            return@Column
        }
        val fold =
            Folds(folds.value) { key -> folds.value = if (key in folds.value) folds.value - key else folds.value + key }
        LazyColumn(modifier = Modifier.fillMaxSize().testTag("team-rows")) {
            teams(shown.teams, live, fold, onOpen, folded = false)
            if (shown.hidden.isNotEmpty()) {
                val open = HIDDEN in fold.keys
                item(key = HIDDEN) { HiddenTeams(open, onToggle = { fold.toggle(HIDDEN) }) }
                if (open) teams(shown.hidden, live, fold, onOpen, folded = true)
            }
        }
    }
}

/** The rows that the user folded or opened, by key, and how a tap changes one. */
private class Folds(
    val keys: Set<String>,
    val toggle: (String) -> Unit,
)

/** The key of "Hidden teams" among the folds. */
private const val HIDDEN = "hidden-teams"

/** The key of a team's "See all channels" among the folds. */
private fun allChannels(team: String) = "all|$team"

/**
 * The rows of [teams]: each team open unless the user folded it ([folded]: the hidden teams are folded unless the
 * user opened them), its channels under it.
 */
private fun LazyListScope.teams(
    teams: List<TeamRow>,
    live: LiveAccount,
    folds: Folds,
    onOpen: (String) -> Unit,
    folded: Boolean,
) {
    for (team in teams) {
        val open = (team.id in folds.keys) == folded
        item(key = "team-${team.id}") { TeamLine(team, open, live, onToggle = { folds.toggle(team.id) }) }
        if (!open) continue
        val all = allChannels(team.id) in folds.keys
        for (channel in team.channels.filter { all || it.shown }) {
            item(key = "channel-${channel.id}") { ChannelLine(channel, onOpen = { onOpen(channelTarget(channel.id)) }) }
        }
        if (team.hiddenChannels > 0u) {
            item(key = "all-${team.id}") {
                SeeAllChannels(team, all, onToggle = { folds.toggle(allChannels(team.id)) })
            }
        }
    }
}

@Composable
private fun TeamLine(
    team: TeamRow,
    open: Boolean,
    live: LiveAccount,
    onToggle: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .height(TeamHeight)
                .clickable(onClick = onToggle)
                .padding(horizontal = 12.dp)
                .testTag("team-row"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(
            imageVector = if (open) Glyphs.ChevronDown else Glyphs.ChevronRight,
            contentDescription = stringResource(if (open) R.string.teams_fold else R.string.teams_unfold),
            tint = palette.mutedForeground,
            modifier = Modifier.size(16.dp),
        )
        TeamFace(team.id, team.initials, team.colour, TeamFaceSize, live.teamPictures, picture = team.picture)
        Text(
            text = team.name,
            style = MaterialTheme.typography.bodyLarge,
            fontWeight = if (team.unread) FontWeight.Bold else FontWeight.Normal,
            color = colors.onBackground,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f).testTag("team-name"),
        )
        if (team.archived) {
            Icon(
                Glyphs.Archive,
                contentDescription = stringResource(R.string.teams_archived),
                tint = palette.mutedForeground,
                modifier = Modifier.size(16.dp),
            )
        }
    }
}

@Composable
private fun ChannelLine(
    channel: ChannelRow,
    onOpen: () -> Unit,
) {
    val unread = channel.unread > 0u
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .height(ChannelHeight)
                .clickable(onClick = onOpen)
                .padding(start = ChannelIndent, end = 16.dp)
                .testTag("channel-row"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            text = channel.name,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = if (unread) FontWeight.Bold else FontWeight.Normal,
            color = MaterialTheme.colorScheme.onBackground,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false).testTag("channel-name"),
        )
        ChannelMark(channel.kind)
    }
}

@Composable
private fun SeeAllChannels(
    team: TeamRow,
    all: Boolean,
    onToggle: () -> Unit,
) {
    val words =
        if (all) {
            stringResource(R.string.teams_fewer_channels)
        } else {
            stringResource(R.string.teams_all_channels, team.hiddenChannels.toInt())
        }
    Text(
        text = words,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable(onClick = onToggle)
                .padding(start = ChannelIndent, end = 16.dp, top = 10.dp, bottom = 10.dp)
                .testTag("see-all-channels"),
    )
}

@Composable
private fun HiddenTeams(
    open: Boolean,
    onToggle: () -> Unit,
) {
    val palette = LocalTeamsPalette.current
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable(onClick = onToggle)
                .padding(horizontal = 12.dp, vertical = 12.dp)
                .testTag("hidden-teams"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(
            imageVector = if (open) Glyphs.ChevronDown else Glyphs.ChevronRight,
            contentDescription = null,
            tint = palette.mutedForeground,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = stringResource(R.string.teams_hidden),
            style = MaterialTheme.typography.labelLarge,
            color = palette.mutedForeground,
        )
    }
}

/** What the list says in place of the teams: loading, none, or that they cannot be read. */
@Composable
private fun Note(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.bodyMedium,
        color = LocalTeamsPalette.current.mutedForeground,
        textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth().padding(24.dp).testTag("teams-note"),
    )
}
