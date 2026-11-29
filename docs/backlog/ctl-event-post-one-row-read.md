---
worth: later
status: open
where: crates/ngteams/src/ctl/reads.rs (event_row, Posts::of_message), crates/teams-store/src/teams.rs (reply_roots)
added: 2026-11-29
---
# A channel message event reads all the reply roots of its channel

Not seen in a run. It is a conclusion from the code. To find the post of a channel message, `event_row` reads all
`reply_roots` rows of the channel (`Core::reply_roots`) and keeps only the row of the one message. The event hub holds
the later events while it reads. In a busy channel with a long stored history, each message event of a burst reads
the full list again.

To do: add a read of the root of one message (`Store::reply_root(conversation, message)`, through the engine and
`Core`), and use it in `Posts::of_message`.
