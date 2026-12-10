---
worth: maybe
where: crates/teams-core/src/sync.rs (history_removed)
added: 2026-12-10
---
# A removed history and a later own leave, on a store without the messages between

A listed chat whose `clearHistoryTime` is before its last message stays hidden when that message is the account's own
leave and the store has no countable message after the time (`history_removed`). This is correct when the store has
the messages. It is not correct when the account removed the history, was added again, got messages, and then left
again, and this store did not read the messages between (a new install, or the full cycle between two catch-ups). Then
Teams keeps the chat listed, but this client hides it, and nothing newer comes to bring it back.

Before a fix, capture whether the service keeps an old `clearHistoryTime` after the account is added again. If it
does, read the chat's messages after the time before the decision, or keep the chat listed when the store neither has
the chat nor a forgotten tombstone for it.
