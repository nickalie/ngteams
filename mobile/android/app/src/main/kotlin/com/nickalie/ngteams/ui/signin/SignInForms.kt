package com.nickalie.ngteams.ui.signin

import android.net.Uri
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.testTag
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
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

@Composable
internal fun Muted(
    text: String,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        style = MaterialTheme.typography.bodyMedium,
        color = LocalTeamsPalette.current.mutedForeground,
        modifier = modifier,
    )
}

/**
 * Where the account is, as the desktop's choice shows it: two segments in a frame, "Microsoft 365" and "Own server",
 * the chosen one filled in the brand colour.
 */
@Composable
internal fun KindChoice(
    state: SignInState,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val outer = RoundedCornerShape(8.dp)
    Row(
        modifier =
            modifier
                .fillMaxWidth()
                .border(BorderStroke(1.dp, colors.outline), outer)
                .padding(2.dp)
                .selectableGroup()
                .testTag("sign-in-kind"),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        for (kind in Kind.entries) {
            val chosen = state.kind == kind
            Box(
                modifier =
                    Modifier
                        .weight(1f)
                        .heightIn(min = 40.dp)
                        .background(if (chosen) colors.primary else colors.surface, RoundedCornerShape(6.dp))
                        .selectable(
                            selected = chosen,
                            enabled = !state.working,
                            role = Role.RadioButton,
                            onClick = { state.choose(kind) },
                        ).testTag("sign-in-kind-${kind.name.lowercase()}"),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text =
                        stringResource(
                            when (kind) {
                                Kind.Microsoft -> R.string.sign_in_kind_microsoft
                                Kind.Own -> R.string.sign_in_kind_own
                            },
                        ),
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = if (chosen) FontWeight.SemiBold else FontWeight.Normal,
                    color = if (chosen) colors.onPrimary else colors.onSurface,
                )
            }
        }
    }
}

/** The work account of a Microsoft 365 sign-in, as Teams' own sign-in asks for it; fixed when it signs in again. */
@Composable
internal fun MicrosoftForm(
    state: SignInState,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    OutlinedTextField(
        value = state.account,
        onValueChange = {
            state.account = it
            state.edited()
        },
        enabled = !state.working && !state.fixed,
        placeholder = { Text(stringResource(R.string.ms_account_placeholder)) },
        singleLine = true,
        keyboardOptions =
            KeyboardOptions(
                keyboardType = KeyboardType.Email,
                imeAction = ImeAction.Done,
                autoCorrectEnabled = false,
            ),
        keyboardActions = KeyboardActions(onDone = { onDone() }),
        modifier = modifier.fillMaxWidth().testTag("sign-in-account"),
    )
}

/** The address, the user name, the password and, for a new account, the certificate authority file. */
@Composable
internal fun OwnForm(
    state: SignInState,
    onServerLeft: () -> Unit,
    onPickCa: () -> Unit,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val open = !state.working
    var focused by remember { mutableStateOf(false) }
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Field(
            tag = "server",
            label = stringResource(R.string.sign_in_server),
            value = state.server,
            onValue = {
                state.server = it
                state.edited()
            },
            enabled = open && !state.fixed,
            placeholder = stringResource(R.string.sign_in_server_placeholder),
            keyboard = KeyboardType.Uri,
            modifier =
                Modifier.onFocusChanged {
                    if (focused && !it.isFocused) onServerLeft()
                    focused = it.isFocused
                },
        )
        Field(
            tag = "user",
            label = stringResource(R.string.sign_in_user),
            value = state.user,
            onValue = {
                state.user = it
                state.edited()
            },
            enabled = open && !state.fixed,
            keyboard = KeyboardType.Email,
        )
        PasswordField(
            tag = "password",
            label = stringResource(R.string.sign_in_password),
            value = state.password,
            onValue = {
                state.password = it
                state.edited()
            },
            enabled = open,
            onDone = if (state.fixed) onDone else null,
        )
        if (!state.fixed) CaField(state.caFile, open, onPickCa, onClear = { state.caFile = null })
    }
}

/**
 * The certificate authority file: the name of the file picked on its own line, so that the full name shows when it
 * fits, then "Choose file" and, with a file, "Remove file".
 */
@Composable
private fun CaField(
    chosen: CaChoice?,
    enabled: Boolean,
    onPick: () -> Unit,
    onClear: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalTeamsPalette.current
    Column(modifier = modifier.testTag("sign-in-ca-file"), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = stringResource(R.string.sign_in_ca_file),
            style = MaterialTheme.typography.bodySmall,
            color = palette.mutedForeground,
        )
        Text(
            text = chosen?.name ?: stringResource(R.string.sign_in_ca_none),
            style = MaterialTheme.typography.bodyLarge,
            color = if (chosen == null) palette.mutedForeground else MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.MiddleEllipsis,
            modifier = Modifier.fillMaxWidth().testTag("sign-in-ca-name"),
        )
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onPick, enabled = enabled, modifier = Modifier.testTag("sign-in-ca-choose")) {
                Text(stringResource(R.string.sign_in_ca_choose))
            }
            if (chosen != null) {
                TextButton(onClick = onClear, enabled = enabled, modifier = Modifier.testTag("sign-in-ca-clear")) {
                    Text(stringResource(R.string.sign_in_ca_clear))
                }
            }
        }
    }
}

/** The form of the first administrator: the setup code if the server asks for one, the user, the name, the password. */
@Composable
internal fun SetupForm(
    state: SignInState,
    codeRequired: Boolean,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val open = !state.working
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Muted(
            stringResource(R.string.sign_in_server_line, state.server.trim()),
            Modifier.testTag("sign-in-server-line"),
        )
        if (codeRequired) {
            Field(
                tag = "code",
                label = stringResource(R.string.setup_code),
                value = state.code,
                onValue = {
                    state.code = it
                    state.edited()
                },
                enabled = open,
                placeholder = stringResource(R.string.setup_code_placeholder),
            )
        }
        Field(
            tag = "user",
            label = stringResource(R.string.sign_in_user),
            value = state.user,
            onValue = {
                state.user = it
                state.edited()
            },
            enabled = open,
            keyboard = KeyboardType.Email,
        )
        Field(
            tag = "display-name",
            label = stringResource(R.string.setup_display_name),
            value = state.displayName,
            onValue = {
                state.displayName = it
                state.edited()
            },
            enabled = open,
        )
        NewPasswordFields(state, onDone)
    }
}

/** The form of a password that must change: the server and the user on a line each, then the new password two times. */
@Composable
internal fun NewPasswordForm(
    state: SignInState,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Muted(
            stringResource(R.string.sign_in_server_line, state.server.trim()),
            Modifier.testTag("sign-in-server-line"),
        )
        Muted(stringResource(R.string.sign_in_user_line, state.user.trim()), Modifier.testTag("sign-in-user-line"))
        NewPasswordFields(state, onDone)
    }
}

@Composable
private fun ColumnScope.NewPasswordFields(
    state: SignInState,
    onDone: () -> Unit,
) {
    PasswordField(
        tag = "new-password",
        label = stringResource(R.string.sign_in_password),
        value = state.newPassword,
        onValue = {
            state.newPassword = it
            state.edited()
        },
        enabled = !state.working,
    )
    PasswordField(
        tag = "confirm",
        label = stringResource(R.string.confirm_password),
        value = state.confirm,
        onValue = {
            state.confirm = it
            state.edited()
        },
        enabled = !state.working,
        onDone = onDone,
    )
}

@Composable
private fun Field(
    tag: String,
    label: String,
    value: String,
    onValue: (String) -> Unit,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    keyboard: KeyboardType = KeyboardType.Text,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValue,
        enabled = enabled,
        label = { Text(label) },
        placeholder = placeholder?.let { { Text(it) } },
        singleLine = true,
        keyboardOptions =
            KeyboardOptions(
                keyboardType = keyboard,
                imeAction = ImeAction.Next,
                autoCorrectEnabled = false,
            ),
        modifier = modifier.fillMaxWidth().testTag("sign-in-$tag"),
    )
}

/** A password field, with "Show password" under it. [onDone], if set, sends the form from the keyboard. */
@Composable
private fun PasswordField(
    tag: String,
    label: String,
    value: String,
    onValue: (String) -> Unit,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onDone: (() -> Unit)? = null,
) {
    var shown by remember { mutableStateOf(false) }
    Column(modifier = modifier) {
        OutlinedTextField(
            value = value,
            onValueChange = onValue,
            enabled = enabled,
            label = { Text(label) },
            singleLine = true,
            visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
            keyboardOptions =
                KeyboardOptions(
                    keyboardType = KeyboardType.Password,
                    imeAction = if (onDone != null) ImeAction.Done else ImeAction.Next,
                    autoCorrectEnabled = false,
                ),
            keyboardActions = KeyboardActions(onDone = { onDone?.invoke() }),
            modifier = Modifier.fillMaxWidth().testTag("sign-in-$tag"),
        )
        Row(
            modifier =
                Modifier
                    .toggleable(value = shown, role = Role.Checkbox, onValueChange = { shown = it })
                    .padding(vertical = 2.dp)
                    .testTag("sign-in-$tag-show"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Checkbox(checked = shown, onCheckedChange = null)
            Text(
                text = stringResource(R.string.sign_in_show_password),
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(start = 8.dp),
            )
        }
    }
}
