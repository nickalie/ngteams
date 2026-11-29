package com.nickalie.ngteams.ui.start

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchColors
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.FirstRunChoices
import com.nickalie.ngteams.core.ffi.FirstRunStatus
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

/**
 * The first screen: the name of the app, then the first-run screen of the desktop (its three switches and "Confirm").
 * After the confirmation it shows what comes next. While [status] is null (the facade did not answer yet), only the
 * name shows. [onChoose] gets the switches after each change, [onConfirm] gets them on "Confirm". [unsaved] shows that
 * the last change or confirmation was not saved.
 */
@Composable
fun StartScreen(
    status: FirstRunStatus?,
    onChoose: (FirstRunChoices) -> Unit,
    onConfirm: (FirstRunChoices) -> Unit,
    modifier: Modifier = Modifier,
    unsaved: Boolean = false,
) {
    val colors = MaterialTheme.colorScheme
    Box(
        modifier =
            modifier
                .fillMaxSize()
                .background(colors.background)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .verticalScroll(rememberScrollState())
                .testTag("start"),
        contentAlignment = Alignment.TopCenter,
    ) {
        Column(
            modifier = Modifier.widthIn(max = 520.dp).padding(horizontal = 20.dp, vertical = 32.dp),
            verticalArrangement = Arrangement.spacedBy(28.dp),
        ) {
            AppName()
            when {
                status == null -> Unit
                status.confirmed -> NextStep(held = status.held)
                else -> FirstRun(status.choices, onChoose, onConfirm, unsaved = unsaved)
            }
        }
    }
}

@Composable
private fun AppName(modifier: Modifier = Modifier) {
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Image(
            painter = painterResource(R.drawable.ngteams_mark),
            contentDescription = null,
            modifier = Modifier.size(48.dp),
        )
        Text(
            text = stringResource(R.string.app_name),
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onBackground,
            modifier = Modifier.testTag("start-app-name"),
        )
    }
}

/** A sheet of the start screen: a shadowed sheet, or flat with a border where the theme has no depth. */
@Composable
private fun Sheet(
    tag: String,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val palette = LocalTeamsPalette.current
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = modifier.fillMaxWidth().testTag(tag),
        shape = RoundedCornerShape(if (palette.depth) 12.dp else 4.dp),
        color = colors.surface,
        contentColor = colors.onSurface,
        shadowElevation = if (palette.depth) 2.dp else 0.dp,
        border = BorderStroke(1.dp, colors.outline),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            content()
        }
    }
}

@Composable
private fun FirstRun(
    saved: FirstRunChoices,
    onChoose: (FirstRunChoices) -> Unit,
    onConfirm: (FirstRunChoices) -> Unit,
    modifier: Modifier = Modifier,
    unsaved: Boolean = false,
) {
    val palette = LocalTeamsPalette.current
    var choices by remember(saved) { mutableStateOf(saved) }
    val change = { changed: FirstRunChoices ->
        choices = changed
        onChoose(changed)
    }
    Sheet("first-run", modifier) {
        Text(
            text = stringResource(R.string.first_run_title),
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.SemiBold,
        )
        Text(
            text = stringResource(R.string.first_run_intro),
            style = MaterialTheme.typography.bodyMedium,
            color = palette.mutedForeground,
        )
        Choices(choices, change)
        Text(
            text = stringResource(R.string.first_run_calls),
            style = MaterialTheme.typography.bodySmall,
            color = palette.mutedForeground,
            modifier = Modifier.testTag("first-run-calls"),
        )
        if (unsaved) {
            Text(
                text = stringResource(R.string.first_run_unsaved),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.testTag("first-run-unsaved"),
            )
        }
        Button(
            onClick = { onConfirm(choices) },
            modifier = Modifier.fillMaxWidth().testTag("first-run-confirm"),
        ) {
            Text(stringResource(R.string.first_run_confirm))
        }
    }
}

/** The three switches; [onChange] gets all three after a change of one. */
@Composable
private fun Choices(
    choices: FirstRunChoices,
    onChange: (FirstRunChoices) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Choice(
            id = "send-typing",
            label = stringResource(R.string.first_run_typing),
            checked = choices.sendTyping,
            onChange = { onChange(choices.copy(sendTyping = it)) },
        )
        Choice(
            id = "send-read-receipts",
            label = stringResource(R.string.first_run_read_receipts),
            checked = choices.sendReadReceipts,
            onChange = { onChange(choices.copy(sendReadReceipts = it)) },
        )
        Choice(
            id = "send-presence",
            label = stringResource(R.string.first_run_presence),
            checked = choices.sendPresence,
            onChange = { onChange(choices.copy(sendPresence = it)) },
        )
    }
}

/** A switch and its label: the whole row toggles it, as one control for TalkBack. */
@Composable
private fun Choice(
    id: String,
    label: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .toggleable(value = checked, role = Role.Switch, onValueChange = onChange)
                .padding(vertical = 4.dp)
                .testTag("first-run-$id"),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Switch(checked = checked, onCheckedChange = null, colors = switchColors())
        Text(text = label, style = MaterialTheme.typography.bodyLarge)
    }
}

/** As the desktop draws an off switch: a filled track and a thumb in the sheet's colour. */
@Composable
private fun switchColors(): SwitchColors {
    val track = LocalTeamsPalette.current.offSwitch
    return SwitchDefaults.colors(
        uncheckedThumbColor = MaterialTheme.colorScheme.surface,
        uncheckedTrackColor = track,
        uncheckedBorderColor = track,
    )
}

/**
 * What follows the confirmation: the choices are saved, or [held] until the app closes because the settings file could
 * not be read, and a later version of the app signs in.
 */
@Composable
private fun NextStep(
    held: Boolean,
    modifier: Modifier = Modifier,
) {
    Sheet("start-next", modifier) {
        Text(
            text = stringResource(if (held) R.string.start_held else R.string.start_saved),
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.SemiBold,
        )
        Text(
            text = stringResource(R.string.start_sign_in_later),
            style = MaterialTheme.typography.bodyMedium,
            color = LocalTeamsPalette.current.mutedForeground,
        )
    }
}
