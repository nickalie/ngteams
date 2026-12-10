---
worth: later
where: crates/teams-mock/src/writes.rs, crates/ngteams/tests/support/linux/qa_leave_chat_window.rs, crates/teams-core/tests/engine.rs
added: 2026-12-10
---
# the mock's add to a group chat stores and pushes nothing

`writes::add_members` of `teams-mock` adds the people and moves the roster on, but it stores no
`ThreadActivity/AddMember` line and queues no `ThreadUpdate`. `remove_member` does both for a removal. Teams sends
the `AddMember` line (with `<target>` and `<sharehistorytime>` per member, `docs/protocol/chat.md`) and the thread's
update to the members.

Because of this, the step `roster_changes_with_the_flyout_open` of the leave QA (`qa_leave_chat_window`) makes the
pushes of the add itself (`pushes_of_the_add`, `read_as`), and posts one more line from c.

Next step: give `add_members` an `added_line` next to `removed_line` and queue the thread's update, as
`remove_member` does. Then remove `pushes_of_the_add`, `read_as` and the extra post from the QA. Some engine tests use the
silent add on purpose, for example `a_thread_update_of_a_stored_group_chat_reads_its_people_again_unless_its_roster_is_no_newer`
in `crates/teams-core/tests/engine.rs` ("nothing told b yet"). Change them so that they do not depend on it.
