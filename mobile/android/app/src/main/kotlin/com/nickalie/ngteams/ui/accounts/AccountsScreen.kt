package com.nickalie.ngteams.ui.accounts

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.nickalie.ngteams.R
import com.nickalie.ngteams.core.ffi.AccountInfo
import com.nickalie.ngteams.ui.chats.ChatListPane
import com.nickalie.ngteams.ui.chats.Danger
import com.nickalie.ngteams.ui.chats.LiveAccount
import com.nickalie.ngteams.ui.chats.NEW_CHAT
import com.nickalie.ngteams.ui.chats.countText
import com.nickalie.ngteams.ui.common.Glyphs
import com.nickalie.ngteams.ui.theme.LocalTeamsPalette

private val RailWidth = 64.dp
private val AvatarSize = 40.dp
private val MenuAvatarSize = 40.dp
private const val SIGNED_OUT_ALPHA = 0.45f
private const val RING_ALPHA = 0.9f
private const val ADD_BORDER_ALPHA = 0.4f
private const val ADD_TEXT_ALPHA = 0.72f

/** What the user can do with the accounts. */
class AccountActions(
    val onShow: (String) -> Unit,
    val onAdd: () -> Unit,
    val onSignInAgain: (AccountInfo) -> Unit,
    val onSignOut: (String) -> Unit,
    val onRemove: (String) -> Unit,
    val onOpenChat: (String) -> Unit = {},
)

/**
 * The accounts of the desktop: the rail of their avatars on the frame (the shown one ringed, a signed-out one faded,
 * another one with its unread total as a badge, "+" under them), and the shown account beside it: its chat list
 * while it runs ([live]). A tap on the shown avatar opens its account menu.
 */
@Composable
fun AccountsScreen(
    accounts: List<AccountInfo>,
    shown: AccountInfo,
    end: RunEnd?,
    signedOut: (String) -> Boolean,
    actions: AccountActions,
    modifier: Modifier = Modifier,
    problem: Boolean = false,
    live: (String) -> LiveAccount? = { null },
) {
    val palette = LocalTeamsPalette.current
    Row(
        modifier =
            modifier
                .fillMaxSize()
                .background(Brush.verticalGradient(listOf(palette.frameStart, palette.frameEnd)))
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .testTag("accounts"),
    ) {
        Rail(accounts, shown, signedOut, actions, unread = { id -> live(id)?.unreadChats ?: 0L })
        AccountPane(
            account = shown,
            end = end,
            problem = problem,
            live = live(shown.id).takeIf { end == null },
            onSignInAgain = { actions.onSignInAgain(shown) },
            onOpenChat = actions.onOpenChat,
        )
    }
}

@Composable
private fun Rail(
    accounts: List<AccountInfo>,
    shown: AccountInfo,
    signedOut: (String) -> Boolean,
    actions: AccountActions,
    unread: (String) -> Long,
    modifier: Modifier = Modifier,
) {
    val palette = LocalTeamsPalette.current
    Column(
        modifier =
            modifier
                .width(RailWidth)
                .fillMaxHeight()
                .verticalScroll(rememberScrollState())
                .padding(vertical = 12.dp)
                .testTag("rail-accounts"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        accounts.forEachIndexed { index, account ->
            if (account.id == shown.id) {
                ShownAvatar(account, signedOut(account.id), actions)
            } else {
                Box {
                    RailAvatar(
                        account = account,
                        ringed = false,
                        faded = signedOut(account.id),
                        modifier =
                            Modifier
                                .clickable(role = Role.Button, onClick = { actions.onShow(account.id) })
                                .testTag("rail-account-$index"),
                    )
                    val count = unread(account.id)
                    if (count > 0) RailBadge(count, Modifier.align(Alignment.TopEnd).testTag("rail-unread-$index"))
                }
            }
        }
        val add = stringResource(R.string.rail_add_account)
        Box(
            modifier =
                Modifier
                    .size(AvatarSize)
                    .clip(CircleShape)
                    .border(BorderStroke(1.dp, palette.onFrame.copy(alpha = ADD_BORDER_ALPHA)), CircleShape)
                    .clickable(role = Role.Button, onClick = actions.onAdd)
                    .semantics(mergeDescendants = true) { contentDescription = add }
                    .testTag("rail-add-account"),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = "+",
                style = MaterialTheme.typography.titleLarge,
                color = palette.onFrame.copy(alpha = ADD_TEXT_ALPHA),
            )
        }
    }
}

/** The shown account's avatar, which opens its account menu. */
@Composable
private fun ShownAvatar(
    account: AccountInfo,
    signedOut: Boolean,
    actions: AccountActions,
    modifier: Modifier = Modifier,
) {
    var menu by remember { mutableStateOf(false) }
    Box(modifier = modifier) {
        RailAvatar(
            account = account,
            ringed = true,
            faded = signedOut,
            modifier = Modifier.clickable(role = Role.Button, onClick = { menu = true }).testTag("rail-status"),
        )
        DropdownMenu(
            expanded = menu,
            onDismissRequest = { menu = false },
            modifier = Modifier.testTag("account-menu"),
        ) {
            MenuHeader(account)
            HorizontalDivider()
            if (!signedOut) {
                DropdownMenuItem(
                    text = { Text(stringResource(R.string.account_menu_sign_out)) },
                    onClick = {
                        menu = false
                        actions.onSignOut(account.id)
                    },
                    modifier = Modifier.testTag("account-menu-sign-out"),
                )
            }
            DropdownMenuItem(
                text = { Text(stringResource(R.string.account_menu_remove), color = MaterialTheme.colorScheme.error) },
                onClick = {
                    menu = false
                    actions.onRemove(account.id)
                },
                modifier = Modifier.testTag("account-menu-remove"),
            )
        }
    }
}

/** The account at the top of its menu: its avatar, its name, and what tells it apart. */
@Composable
private fun MenuHeader(
    account: AccountInfo,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.padding(horizontal = 12.dp, vertical = 8.dp).testTag("account-menu-account"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Initials(account, MenuAvatarSize)
        Column {
            Text(account.shownName(), style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            Text(
                account.detail(),
                style = MaterialTheme.typography.bodySmall,
                color = LocalTeamsPalette.current.mutedForeground,
            )
        }
    }
}

@Composable
private fun RailAvatar(
    account: AccountInfo,
    ringed: Boolean,
    faded: Boolean,
    modifier: Modifier = Modifier,
) {
    val ring = LocalTeamsPalette.current.onFrame.copy(alpha = if (ringed) RING_ALPHA else 0f)
    Box(
        modifier =
            modifier
                .clip(CircleShape)
                .border(BorderStroke(2.dp, ring), CircleShape)
                .padding(2.dp)
                .alpha(if (faded) SIGNED_OUT_ALPHA else 1f)
                .semantics { contentDescription = account.shownName() },
    ) {
        Initials(account, AvatarSize)
    }
}

/** The initials of the account in a circle of the brand colour. */
@Composable
private fun Initials(
    account: AccountInfo,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier.size(size).clip(CircleShape).background(MaterialTheme.colorScheme.primary),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = initials(account.shownName()),
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onPrimary,
        )
    }
}

/** The unread total of an account that does not show, on its avatar's corner, in Teams' red. */
@Composable
private fun RailBadge(
    count: Long,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier =
            modifier
                .defaultMinSize(minWidth = 18.dp, minHeight = 18.dp)
                .clip(CircleShape)
                .background(Danger)
                .padding(horizontal = 4.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = countText(count),
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.SemiBold,
            color = Color.White,
        )
    }
}

/**
 * The shown account: its chat list while it runs ([live]); else its name and what tells it apart, or that it is
 * signed out, with "Sign in".
 */
@Composable
private fun AccountPane(
    account: AccountInfo,
    end: RunEnd?,
    problem: Boolean,
    live: LiveAccount?,
    onSignInAgain: () -> Unit,
    onOpenChat: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    val pane =
        modifier
            .fillMaxSize()
            .padding(top = 8.dp, end = 8.dp, bottom = 8.dp)
            .clip(MaterialTheme.shapes.medium)
            .background(colors.background)
            .then(if (palette.depth) Modifier else Modifier.border(1.dp, colors.outline, MaterialTheme.shapes.medium))
    if (live != null) {
        Column(modifier = pane.testTag("account-pane")) {
            Box(modifier = Modifier.weight(1f)) {
                ChatListPane(live, onOpenChat, Modifier.fillMaxSize())
                NewChatButton({ onOpenChat(NEW_CHAT) }, Modifier.align(Alignment.BottomEnd).padding(16.dp))
            }
            if (problem) {
                Text(
                    text = stringResource(R.string.account_not_done),
                    color = colors.error,
                    modifier = Modifier.padding(16.dp).testTag("account-problem"),
                )
            }
        }
        return
    }
    Column(
        modifier = pane.padding(20.dp).testTag("account-pane"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = account.shownName(),
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.SemiBold,
            color = colors.onBackground,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.testTag("account-name"),
        )
        Text(
            text = account.detail(),
            style = MaterialTheme.typography.bodyMedium,
            color = palette.mutedForeground,
            modifier = Modifier.testTag("account-detail"),
        )
        RunEndLines(end, onSignInAgain)
        if (problem) {
            Text(
                text = stringResource(R.string.account_not_done),
                color = colors.error,
                modifier = Modifier.testTag("account-problem"),
            )
        }
    }
}

/** New message over the chat list: the desktop's "New message" (Ctrl+N), as the phone's Teams puts it. */
@Composable
private fun NewChatButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    FloatingActionButton(
        onClick = onClick,
        modifier = modifier.testTag("new-chat"),
        containerColor = MaterialTheme.colorScheme.primary,
        contentColor = MaterialTheme.colorScheme.onPrimary,
    ) {
        Icon(Glyphs.SquarePen, contentDescription = stringResource(R.string.new_chat), modifier = Modifier.size(22.dp))
    }
}

/** How the run of the shown account ended: signed out, with "Sign in", or why it did not start. */
@Composable
private fun RunEndLines(
    end: RunEnd?,
    onSignInAgain: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val palette = LocalTeamsPalette.current
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        when (end) {
            RunEnd.SignedOut -> {
                Text(
                    text = stringResource(R.string.account_signed_out),
                    style = MaterialTheme.typography.bodyLarge,
                    color = palette.mutedForeground,
                    modifier = Modifier.padding(top = 16.dp).testTag("account-signed-out"),
                )
                OutlinedButton(onClick = onSignInAgain, modifier = Modifier.testTag("account-sign-in")) {
                    Text(stringResource(R.string.account_sign_in_again))
                }
            }

            is RunEnd.Failed -> {
                Text(
                    text = stringResource(R.string.account_failed, end.reason),
                    color = colors.error,
                    modifier = Modifier.fillMaxWidth().testTag("account-failed"),
                )
            }

            // a stopped run starts again with the next sign-in
            RunEnd.Stopped, null -> {}
        }
    }
}
