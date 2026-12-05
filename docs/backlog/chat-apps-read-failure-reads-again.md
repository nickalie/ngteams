---
worth: later
status: open
where: crates/teams-core/src/team_apps.rs (chat_apps), crates/teams-ui/src/chat_view/app_added.rs (ask_added_apps)
added: 2026-12-05
---
# A failed read of a chat's apps hides the Search buttons of its app lines

Not seen in a run. It is a conclusion from the code. `team_apps::chat_apps` changes a failed HTTP read into an empty
list, and the engine sends it as `Ok`. The chat view then cannot tell a failed read from a chat without apps. It keeps
the lines of that read in `AddedApps::asked`, so it does not read again for them. If the first read fails for a short
time, the buttons under the "added <app> here" lines do not show while the chat stays open. "+" in the compose box
still gives the same command.

To do: make `chat_apps` return the read error (or an `Option`) through the engine and `Core`. When a read fails, the
view removes the lines of that read from `asked`, so that a later render reads again.
