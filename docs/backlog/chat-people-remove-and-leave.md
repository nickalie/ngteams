---
worth: yes
where: crates/teams-ui/src/chat_people.rs, crates/teams-proto/src/write/chat.rs, crates/teams-core/src/outbox.rs
added: 2026-11-10
---
# A chat's people: Remove and Add agents

The chat header's people flyout (`crate::chat_people`) lists a chat's people and adds people, as browser Teams does
(`docs/protocol/chat-service.md`, "Adding people to a chat"). Two of Teams' entries in the same flyout are not built
yet (Leave is built: `docs/protocol/chat-service.md`, "Leaving a group chat"):

- **Remove** (a group chat's member, the × on hover): "Remove <name> from the conversation? They'll still have access
  to the chat history." with Cancel and Remove, then `DELETE v1/threads/<chat>/members/<mri>` with no body (seen
  2026-11-10, held back). The typed write is there (`RemoveChatMember`, which Leave sends with the
  account's own MRI); it needs an outbox kind of its own, the flyout's hover × and its confirm, and the roster read
  again after it went through, as an add does.
- **Add agents** (both kinds of chat): adds a bot or a Copilot agent to the chat. Apps and bots in chats are built
  (`docs/protocol/bots.md`); look at it with that.
