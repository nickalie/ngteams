package com.nickalie.ngteams.ui.signin

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.ui.common.Sheet
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.launch

/**
 * The own-server sign-in of the desktop on its sheet: [state] holds the form, [signIns] sends it, [onSignIn] gets the
 * account that signed in. [keepCa] keeps a certificate authority file that the user picked. [onCancel], if set, closes
 * the screen (the button "Cancel" and the back gesture); the first account has no way back. [held] says that the
 * settings file could not be read.
 */
@Composable
fun SignInScreen(
    state: SignInState,
    signIns: SignIns,
    keepCa: suspend (Uri) -> CaChoice,
    onSignIn: (AccountInfo) -> Unit,
    modifier: Modifier = Modifier,
    onCancel: (() -> Unit)? = null,
    held: Boolean = false,
) {
    val scope = rememberCoroutineScope()
    val submit: () -> Unit = {
        scope.launch { state.submit(signIns)?.let(onSignIn) }
    }
    val pick =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) {
                scope.launch {
                    try {
                        state.caFile = keepCa(uri)
                        state.edited()
                    } catch (error: CaFileException) {
                        state.say(error.said)
                    }
                }
            }
        }
    val scroll = rememberScrollState()
    // a new form starts at its title, as the desktop's card shows it whole
    LaunchedEffect(state.stage) { scroll.scrollTo(0) }
    BackHandler(enabled = state.stage != Stage.SignIn || onCancel != null) {
        if (state.stage != Stage.SignIn) state.back() else onCancel?.invoke()
    }
    Box(
        modifier =
            modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .imePadding()
                .verticalScroll(scroll)
                .testTag("sign-in"),
        contentAlignment = Alignment.TopCenter,
    ) {
        Sheet("sign-in-sheet", Modifier.widthIn(max = 520.dp).padding(horizontal = 20.dp, vertical = 32.dp)) {
            Heading(state.stage)
            if (held) Muted(stringResource(R.string.start_held), Modifier.testTag("sign-in-held"))
            Muted(stringResource(state.asks), Modifier.testTag("sign-in-asks"))
            when (val stage = state.stage) {
                Stage.SignIn -> {
                    OwnForm(
                        state,
                        onServerLeft = { scope.launch { state.serverEntered(signIns) } },
                        onPickCa = { pick.launch(arrayOf("*/*")) },
                        onDone = submit,
                    )
                }

                is Stage.Setup -> {
                    SetupForm(state, stage.codeRequired, onDone = submit)
                }

                Stage.NewPassword -> {
                    NewPasswordForm(state, onDone = submit)
                }
            }
            Status(state)
            Buttons(state, onSend = submit, onCancel = onCancel)
        }
    }
}

/** The logo over the title on the sign-in form, as the desktop and Teams show it; the title alone on the others. */
@Composable
private fun Heading(
    stage: Stage,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        if (stage == Stage.SignIn) {
            Image(
                painter = painterResource(R.drawable.ngteams_mark),
                contentDescription = null,
                modifier = Modifier.size(48.dp).testTag("sign-in-logo"),
            )
        }
        Text(
            text =
                stringResource(
                    when (stage) {
                        Stage.SignIn -> R.string.sign_in_title
                        is Stage.Setup -> R.string.setup_title
                        Stage.NewPassword -> R.string.new_password_title
                    },
                ),
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.testTag("sign-in-title"),
        )
    }
}

/** While a call runs, what the app does; else the problem, if there is one. */
@Composable
private fun Status(
    state: SignInState,
    modifier: Modifier = Modifier,
) {
    val working =
        when (state.stage) {
            Stage.SignIn -> R.string.sign_in_working
            is Stage.Setup -> R.string.setup_working
            Stage.NewPassword -> R.string.new_password_working
        }
    val problem = state.problem
    val text =
        when {
            state.working -> stringResource(working)
            problem?.res != null -> stringResource(problem.res)
            else -> problem?.text
        } ?: return
    Text(
        text = text,
        style = MaterialTheme.typography.bodyMedium,
        color = if (state.working) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.error,
        modifier = modifier.testTag("sign-in-status"),
    )
}

/** The button that sends the form; "Back" on the other forms; "Cancel" on the sign-in form if it can close. */
@Composable
private fun Buttons(
    state: SignInState,
    onSend: () -> Unit,
    modifier: Modifier = Modifier,
    onCancel: (() -> Unit)? = null,
) {
    val send =
        when (state.stage) {
            Stage.SignIn -> R.string.sign_in_send
            is Stage.Setup -> R.string.setup_send
            Stage.NewPassword -> R.string.new_password_send
        }
    Row(modifier = modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Button(onClick = onSend, enabled = !state.working, modifier = Modifier.testTag("sign-in-send")) {
            Text(stringResource(send))
        }
        if (state.stage != Stage.SignIn) {
            OutlinedButton(
                onClick = state::back,
                enabled = !state.working,
                modifier = Modifier.testTag("sign-in-back"),
            ) {
                Text(stringResource(R.string.sign_in_back))
            }
        } else if (onCancel != null) {
            OutlinedButton(
                onClick = onCancel,
                enabled = !state.working,
                modifier = Modifier.testTag("sign-in-cancel"),
            ) {
                Text(stringResource(R.string.sign_in_cancel))
            }
        }
    }
}
