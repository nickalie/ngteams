---
worth: later
status: open
where: crates/teams-ui/src/shell.rs (`show_team_dialog` and its callers)
added: 2026-12-23
---
# Some team dialogs do not give the keyboard back

`Shell::show_team_dialog` keeps the focus after the caller made the dialog. A dialog that takes the focus in its
`new` (for example `ConfirmDialog`, `EditTeamDialog` and `WebhookDialog`) is then kept as its own opener. When it
closes, the focus goes to a handle that is not on the screen. Ctrl+K and the other shortcuts of the shell do nothing
until the user clicks in the window or presses Tab.

`RemoveDialog` does not have this fault: it takes the focus after `show_team_dialog`.

To do: let `show_team_dialog` take a closure that makes the dialog, and keep the focus before the closure runs. Then
add a test that presses Ctrl+K after each dialog closes. The review of task 1351 found this.
