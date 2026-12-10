package com.nickalie.ngteams.ui.chats

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.Candidate
import com.nickalie.ngteams.core.ffi.Draft
import com.nickalie.ngteams.core.ffi.MobileException
import com.nickalie.ngteams.core.ffi.PersonChoice
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.compose.Composer
import com.nickalie.ngteams.ui.compose.ComposerActions
import com.nickalie.ngteams.ui.compose.ComposerState
import com.nickalie.ngteams.ui.compose.Mode
import com.nickalie.ngteams.ui.compose.shown
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.delay

/** What the open chat of the accounts is while New message shows in its place: no chat id looks like it. */
const val NEW_CHAT = "new-message:"

/** How long the "To:" box rests after a change before the directory is asked, as the desktop's pause. */
private const val PEOPLE_PAUSE_MS = 300L

/** What New message holds: the people chosen, what the "To:" box says, and the group name when it shows. */
@Stable
class NewChatState {
    var people by mutableStateOf(listOf<PersonChoice>())
    var query by mutableStateOf("")
    var naming by mutableStateOf(false)
    var name by mutableStateOf("")
    val composer = ComposerState()
}

/**
 * New message, as the desktop's: a "To:" line that takes people one by one (each a chip with a remove mark), what the
 * directory and the account's 1:1 chats offer for what is typed, "Add group name", and the box of the first message.
 * The send makes the chat (or finds the one that exists) through the facade's outbox, then [onStart] opens it.
 */
@Composable
fun NewChatScreen(
    live: LiveAccount,
    onBack: () -> Unit,
    onStart: (String) -> Unit,
    modifier: Modifier = Modifier,
    state: NewChatState = remember { NewChatState() },
) {
    BackHandler(onBack = onBack)
    val context = LocalContext.current
    var found by remember { mutableStateOf(listOf<PersonChoice>()) }
    LaunchedEffect(state.query, state.people) {
        delay(PEOPLE_PAUSE_MS)
        val chosen = state.people.map { it.mri }.toSet()
        found =
            try {
                live.source.findPeople(state.query, deviceClock(context)).filter { it.mri !in chosen }
            } catch (_: MobileException) {
                emptyList()
            }
    }
    val actions =
        remember(live, state) {
            object : ComposerActions {
                override suspend fun candidates(query: String): List<Candidate> = emptyList()

                override suspend fun send(
                    draft: Draft,
                    mode: Mode,
                ): String? =
                    try {
                        val topic = state.name.takeIf { state.naming }
                        val people = state.people.map { it.mri }
                        onStart(live.source.startChat(people, topic, draft, deviceClock(context)))
                        null
                    } catch (failed: MobileException) {
                        failed.shown()
                    }

                override suspend fun typing() = Unit

                override val waitsForSend = true
            }
        }
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .testTag("new-chat-screen"),
    ) {
        NewChatHeader(onBack)
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        ToLine(state)
        if (state.naming) GroupName(state)
        HorizontalDivider(color = MaterialTheme.colorScheme.outline)
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            if (found.isNotEmpty() && (state.query.isNotBlank() || state.people.isEmpty())) {
                Suggestions(found, onPick = { person ->
                    state.people += person
                    state.query = ""
                })
            } else if (state.people.isNotEmpty()) {
                Starting(Modifier.align(Alignment.Center))
            }
        }
        Composer(state.composer, actions)
    }
}

@Composable
private fun NewChatHeader(onBack: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().height(HeaderHeight).padding(end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = onBack, modifier = Modifier.testTag("new-chat-back")) {
            Icon(Glyphs.ArrowLeft, stringResource(R.string.chat_back), tint = MaterialTheme.colorScheme.onBackground)
        }
        Text(
            text = stringResource(R.string.new_chat),
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onBackground,
        )
    }
}

/** The "To:" line: the people chosen as chips, the box that finds more, and the group name's toggle. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ToLine(state: NewChatState) {
    val palette = LocalTeamsPalette.current
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = stringResource(R.string.new_chat_to),
            style = MaterialTheme.typography.bodyMedium,
            color = palette.mutedForeground,
        )
        FlowRow(
            modifier = Modifier.weight(1f).padding(start = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            state.people.forEachIndexed { index, person ->
                PersonChip(person, index, onRemove = { state.people -= person })
            }
            PeopleBox(state)
        }
        IconButton(
            onClick = {
                state.naming = !state.naming
                if (!state.naming) state.name = ""
            },
            modifier = Modifier.testTag("new-chat-name-toggle"),
        ) {
            Icon(
                imageVector = if (state.naming) Glyphs.Minus else Glyphs.Plus,
                contentDescription =
                    stringResource(
                        if (state.naming) R.string.new_chat_remove_group_name else R.string.new_chat_add_group_name,
                    ),
                tint = palette.mutedForeground,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

/** The box of the "To:" line that finds people, with its hint while the line is empty. */
@Composable
private fun PeopleBox(state: NewChatState) {
    val colors = MaterialTheme.colorScheme
    BasicTextField(
        value = state.query,
        onValueChange = { state.query = it },
        singleLine = true,
        textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onBackground),
        cursorBrush = SolidColor(colors.primary),
        modifier = Modifier.widthIn(min = 120.dp).padding(vertical = 4.dp).testTag("new-chat-to"),
        decorationBox = { field ->
            Box {
                if (state.query.isEmpty() && state.people.isEmpty()) {
                    Text(
                        text = stringResource(R.string.new_chat_people_hint),
                        style = MaterialTheme.typography.bodyLarge,
                        color = LocalTeamsPalette.current.mutedForeground,
                    )
                }
                field()
            }
        },
    )
}

@Composable
private fun PersonChip(
    person: PersonChoice,
    index: Int,
    onRemove: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier =
            Modifier
                .clip(RoundedCornerShape(14.dp))
                .background(colors.surface)
                .padding(start = 4.dp, end = 2.dp, top = 2.dp, bottom = 2.dp)
                .testTag("new-chat-person-$index"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Avatar(listOf(person.face), 20.dp)
        Text(text = person.name, style = MaterialTheme.typography.labelLarge, color = colors.onSurface)
        Box(
            modifier = Modifier.size(24.dp).clip(RoundedCornerShape(12.dp)).clickable(onClick = onRemove),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                Glyphs.X,
                contentDescription = stringResource(R.string.new_chat_remove, person.name),
                tint = LocalTeamsPalette.current.mutedForeground,
                modifier = Modifier.size(14.dp),
            )
        }
    }
}

@Composable
private fun GroupName(state: NewChatState) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = stringResource(R.string.new_chat_group_name),
            style = MaterialTheme.typography.bodyMedium,
            color = LocalTeamsPalette.current.mutedForeground,
        )
        BasicTextField(
            value = state.name,
            onValueChange = { state.name = it },
            singleLine = true,
            textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onBackground),
            cursorBrush = SolidColor(colors.primary),
            modifier = Modifier.weight(1f).testTag("new-chat-name"),
        )
    }
}

/** What the directory and the account's chats offer: a tap adds that person to the "To:" line. */
@Composable
private fun Suggestions(
    found: List<PersonChoice>,
    onPick: (PersonChoice) -> Unit,
) {
    val palette = LocalTeamsPalette.current
    LazyColumn(modifier = Modifier.fillMaxSize().testTag("new-chat-suggestions")) {
        itemsIndexed(found, key = { _, person -> person.mri }) { index, person ->
            Row(
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .clickable { onPick(person) }
                        .padding(horizontal = 16.dp, vertical = 10.dp)
                        .testTag("new-chat-suggestion-$index"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Avatar(listOf(person.face), 36.dp, presence = person.presence)
                Column {
                    Text(
                        text = person.name,
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onBackground,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    person.detail?.let {
                        Text(text = it, style = MaterialTheme.typography.labelMedium, color = palette.mutedForeground)
                    }
                }
            }
        }
    }
}

/** "You're starting a new conversation", and what to do next. */
@Composable
private fun Starting(modifier: Modifier = Modifier) {
    Column(
        modifier = modifier.padding(24.dp).testTag("new-chat-starting"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(
            text = stringResource(R.string.new_chat_starting),
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onBackground,
            textAlign = TextAlign.Center,
        )
        Text(
            text = stringResource(R.string.new_chat_starting_hint),
            style = MaterialTheme.typography.bodyMedium,
            color = LocalTeamsPalette.current.mutedForeground,
            textAlign = TextAlign.Center,
        )
    }
}
