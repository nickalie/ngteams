---
worth: later
status: open
where: crates/teams-mobile/src/writes.rs, crates/teams-mobile/src/chat_writes.rs, crates/teams-mobile/tests/compose.rs, crates/ngteams-server
added: 2026-12-11
---
# The outbox notes of the Android chat: three follow-ups

- **One note per message.** `Notes::on_messages` keeps only the newest shown row of each message. A failed reaction
  on a message is hidden while a later edit of the same message is pending or failed, and its "Send again" is hidden
  too. The desktop shows every note of a message (`message_notes` in `teams-ui`). To do: give each message a list of
  notes through the bindings, and show each one in the Android chat.
- **No end-to-end test of the notes.** The store query and `notes_of` have their own tests, but no test runs
  `ChatView::extras` with a failed write and a later sent write on the same message. To do: in `tests/compose.rs`,
  stop the server, edit a message (the row fails), start the server, edit it again, and check that the page shows no
  note on that message.
- **The read after an own reaction has no test of its own.** `ChatView::react` reads the chat again when the first
  attempt of the reaction goes out, because a service may not send the message's update to the account that reacted.
  The own server always sends it, so `tests/compose.rs` sees the chip also without the read. A reaction that goes
  out only on a later attempt gets no read; the update of the message then shows it, as on the desktop. To do: give
  the own server a test switch that sends no update to the account that reacted, and check the chip with it.

The review of task 936 (rounds 1 and 2) found these.
