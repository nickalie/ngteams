---
worth: later
status: open
where: crates/ngteams-server/src/bots/mod.rs (personal_chat), crates/teams-ui/src/chat_list.rs (bot_chat_ids), crates/teams-ui/src/shell/apps.rs (open_bot_chat)
added: 2026-12-05
---
# The own server names a bot chat with the two ids in order, not in Teams' form

Teams names a bot chat `19:<account>_<bot>@unq.gbl.spaces`, the account first and the two ids not sorted
(`docs/protocol/apps.md`). The own server names it with the two ids in order (`personal_chat`). Thus, when the
chat list has no chat with the bot, `Shell::open_bot_chat` first reads the ordered id and then uses Teams' id. Against
Microsoft's service, this is one read of a chat that is not there when the bot's id sorts before the account's. On an
own server, a failed read sends the client to Teams' id, which that server does not use.

To do: let the server also accept (or use) Teams' form for a new bot chat, with the chats that it already made kept
under their ordered ids. Then let the shell open only Teams' id.
