---
worth: maybe
where: crates/teams-core/src/sync.rs (CatchUp::refresh_members)
added: 2026-12-10
---
# Catch-up: a full list reads the people of each group chat whose last message is a member event

A catch-up reads the people of a listed group chat again when its last message is a member event, also when the
listing did not change. A later catch-up follows the list's sync link, which brings only the changed chats, so the
extra read occurs only on a full list read (the first catch-up). A gate on a changed listing lost a failed read: the
next listing of the chat was not changed, and the read was not done again.

Before a fix, measure how many such reads a full list of a real account makes. If they are many, keep a marker of the
last member event that the store applied for each chat, and read again only for a newer one.
