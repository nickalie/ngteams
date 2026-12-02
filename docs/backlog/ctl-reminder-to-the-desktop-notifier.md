---
worth: later
status: open
where: crates/ngteams/src/ctl/calendar.rs (answer, reminder_set), crates/ngteams/tests/ctl_calendar.rs
added: 2026-12-02
---
# The reminder that `ngteamsctl` sets reaches the desktop reminders without a full test or after a late answer

Not seen in a run. It is a conclusion from the code.

`ngteamsctl calendar reminder` gives the reminder that its write set to the meeting reminders of the account
(`MeetingReminders::reminder_set`). Two gaps stay:

- No test drives this hand-off through the app. Only the mapping `write::reminder_set` has a unit test. A test in
  `tests/ctl_calendar.rs` must make the notifier show a soon meeting, send `SetEventAlert` off and make sure that the
  card goes away. For this, the GPUI test clock must agree with the mock's made-up week, which follows the real time,
  and the test must reach the account's `MeetingReminders`.
- The hand-off runs only when the write answers in `EVENT_WRITE_ANSWER`. A write that answers later still goes out,
  but the notifier keeps its old reminder until its next read (`REFRESH`, 5 minutes).

To do: do the hand-off when the write settles (a detached task that awaits the write's own answer), and bound only
the answer to the ctl client. Then add the test above.
