package com.nickalie.ngteams.update

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R

/**
 * The dialog of [update]: the offer of a newer release, the progress of its download, the wait for the confirmation of
 * the platform installer, or why it failed.
 */
@Composable
fun UpdatePrompt(
    update: AppUpdate,
    modifier: Modifier = Modifier,
) {
    val state by update.state.collectAsState()
    when (val now = state) {
        UpdateState.Idle -> {}

        is UpdateState.Available -> {
            AlertDialog(
                onDismissRequest = update::dismiss,
                confirmButton = {
                    TextButton(onClick = update::install) { Text(stringResource(R.string.update_install)) }
                },
                dismissButton = {
                    TextButton(onClick = update::dismiss) { Text(stringResource(R.string.update_later)) }
                },
                title = { Text(stringResource(R.string.update_available_title)) },
                text = { Text(stringResource(R.string.update_available, now.version)) },
                modifier = modifier,
            )
        }

        is UpdateState.Working -> {
            AlertDialog(
                onDismissRequest = {},
                confirmButton = {},
                title = { Text(stringResource(R.string.update_working_title)) },
                text = {
                    Column {
                        Text(stringResource(R.string.update_working, now.version))
                        Spacer(Modifier.height(16.dp))
                        LinearProgressIndicator()
                    }
                },
                modifier = modifier,
            )
        }

        is UpdateState.Confirm -> {
            AlertDialog(
                onDismissRequest = update::dismiss,
                confirmButton = {
                    TextButton(onClick = update::confirm) { Text(stringResource(R.string.update_confirm_open)) }
                },
                dismissButton = {
                    TextButton(onClick = update::dismiss) { Text(stringResource(R.string.update_cancel)) }
                },
                title = { Text(stringResource(R.string.update_confirm_title)) },
                text = { Text(stringResource(R.string.update_confirm, now.version)) },
                modifier = modifier,
            )
        }

        is UpdateState.Failed -> {
            AlertDialog(
                onDismissRequest = update::dismiss,
                confirmButton = { TextButton(onClick = update::dismiss) { Text(stringResource(R.string.update_ok)) } },
                title = { Text(stringResource(R.string.update_failed_title)) },
                text = { Text(stringResource(R.string.update_failed, now.version, now.reason)) },
                modifier = modifier,
            )
        }
    }
}
