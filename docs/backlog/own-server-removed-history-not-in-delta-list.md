---
worth: maybe
where: crates/ngteams-server/src/chatsvc/property_repo.rs (set_cleared_history), crates/ngteams-server/src/chatsvc/repo.rs (list filter)
added: 2026-12-10
---
# The own server: a removed history does not come back in a delta list

`set_cleared_history` writes `clearHistoryTime` and does not move the chat version. The delta list filters a member
who left on `COALESCE(chat_members.left_at, chats.version)`, which stays at `left_at`. Thus an account on two devices
that leaves a group chat on device A and then removes its history there does not get the chat in a later delta list
on device B. Device B shows the chat and its history until a full list read.

Before a fix, capture whether Microsoft's delta list shows a chat again after "Remove chat history". If it does, add a
per-member change marker (a new migration with a `chat_members` column, set to a fresh clock value by
`set_cleared_history`), and make the list filter and order on the greater of the marker and
`COALESCE(left_at, version)`. Do not change `left_at`.
