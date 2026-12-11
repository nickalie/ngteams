package com.nickalie.ngteams.ui.signin

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AlertDialogDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.ui.common.Sheet
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * The sign-in of the desktop on its sheet, Microsoft 365 or an own server: [state] holds the form, [signIns] sends
 * it, [onSignIn] gets the account that signed in. [keepCa] keeps a certificate authority file that the user picked.
 * [onCancel], if set, closes the screen (the button "Cancel" and the back gesture); the first account has no way back.
 * [held] says that the settings file could not be read. The sends run in [scope].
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
    scope: CoroutineScope = rememberCoroutineScope(),
) {
    val (status, problem) = rememberProblemInView()
    val submit: () -> Unit = {
        scope.launch {
            val stage = state.stage
            val account = state.submit(signIns)
            when {
                account != null -> onSignIn(account)
                state.stage == stage && state.problem != null -> problem()
            }
        }
    }
    val pick = rememberCaPick(state, keepCa, onProblem = problem)
    val scroll = rememberScrollState()
    // a new form starts at its title, as the desktop's card shows it whole
    LaunchedEffect(state.stage) { scroll.scrollTo(0) }
    SignInBack(state, onCancel)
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
            if (state.choosing) KindChoice(state)
            when (val stage = state.stage) {
                Stage.SignIn -> {
                    if (state.kind == Kind.Microsoft) {
                        MicrosoftForm(state, onDone = submit)
                    } else {
                        OwnForm(
                            state,
                            onServerLeft = { scope.launch { state.serverEntered(signIns) } },
                            onPickCa = pick,
                            onDone = submit,
                        )
                    }
                }

                is Stage.Setup -> {
                    SetupForm(state, stage.codeRequired, onDone = submit)
                }

                Stage.NewPassword -> {
                    NewPasswordForm(state, onDone = submit)
                }
            }
            Status(state, Modifier.bringIntoViewRequester(status))
            Buttons(state, onSend = submit, onCancel = onCancel)
        }
    }
    RefusedHost(state, signIns, scope, onSignIn, onProblem = problem)
}

/** The place of the problem line, and what brings it into view after each new problem. */
@Composable
private fun rememberProblemInView(): Pair<BringIntoViewRequester, () -> Unit> {
    val status = remember { BringIntoViewRequester() }
    // the keyboard can cover the end of the form, where a problem shows
    var problems by remember { mutableIntStateOf(0) }
    LaunchedEffect(problems) { if (problems > 0) status.bringIntoView() }
    return status to { problems += 1 }
}

/** The dialog of a refused identity provider host, while [state] has one; [onProblem] when the line shows. */
@Composable
private fun RefusedHost(
    state: SignInState,
    signIns: SignIns,
    scope: CoroutineScope,
    onSignIn: (AccountInfo) -> Unit,
    onProblem: () -> Unit,
) {
    val asked = state.refusedHost ?: return
    HostDialog(
        asked,
        onAdd = {
            scope.launch {
                val account = state.addHost(signIns)
                if (account != null) onSignIn(account) else onProblem()
            }
        },
        onDecline = {
            state.declineHost()
            onProblem()
        },
    )
}

/** Asks the user to add the identity provider's host that the sign-in refused, as the desktop's `idp_hosts`. */
@Composable
private fun HostDialog(
    asked: RefusedHost,
    onAdd: () -> Unit,
    onDecline: () -> Unit,
) {
    // a theme with no depth shows no shadow: the edge line shows where the dialog ends, as on the panes
    val edge =
        if (LocalTeamsPalette.current.depth) {
            Modifier
        } else {
            Modifier.border(1.dp, MaterialTheme.colorScheme.outline, AlertDialogDefaults.shape)
        }
    AlertDialog(
        onDismissRequest = onDecline,
        confirmButton = {
            TextButton(onClick = onAdd, modifier = Modifier.testTag("ms-host-add")) {
                Text(stringResource(R.string.ms_host_add))
            }
        },
        dismissButton = {
            TextButton(onClick = onDecline, modifier = Modifier.testTag("ms-host-decline")) {
                Text(stringResource(R.string.ms_host_decline))
            }
        },
        title = { Text(stringResource(R.string.ms_host_title)) },
        text = { Text(stringResource(R.string.ms_host_text, asked.host, asked.upn)) },
        modifier = edge.testTag("ms-host-dialog"),
    )
}

/** "Choose file": the file picker of the system, then [keepCa] keeps the file; [onProblem] when it refuses it. */
@Composable
private fun rememberCaPick(
    state: SignInState,
    keepCa: suspend (Uri) -> CaChoice,
    onProblem: () -> Unit,
): () -> Unit {
    val scope = rememberCoroutineScope()
    val launcher =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) {
                scope.launch {
                    try {
                        state.caFile = keepCa(uri)
                        state.edited()
                    } catch (error: CaFileException) {
                        state.say(error.said)
                        onProblem()
                    }
                }
            }
        }
    return { launcher.launch(arrayOf("*/*")) }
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
    val problem = state.problem
    val text =
        when {
            state.working -> stringResource(state.workingText)
            problem?.res != null && problem.arg != null -> stringResource(problem.res, problem.arg)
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

/** Back goes to the form before, or cancels the sign-in; never while a call runs. */
@Composable
private fun SignInBack(
    state: SignInState,
    onCancel: (() -> Unit)?,
) {
    BackHandler(enabled = state.stage != Stage.SignIn || onCancel != null) {
        // a cancel drops the result of the call, but the account still signs in
        if (state.working) return@BackHandler
        if (state.stage != Stage.SignIn) state.back() else onCancel?.invoke()
    }
}
