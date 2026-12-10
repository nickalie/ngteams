# No engine test that a dominant-speaker change moves a group call's receiving lines

Video following the speaker depends on `show_participants` running on `MediaChange::Speakers`
(`crates/teams-core/src/calling.rs`). The gallery's unit tests drive `Gallery::speakers` and `assign` directly, and the
group-call tests (`crates/teams-core/tests/calls/group.rs`) have fewer participants than `GROUP_SLOTS`, so dropping that
call would pass every test.

Add an engine test with more camera-on participants than `GROUP_SLOTS` whose mixer (the own server's or a fake
session) reports a dominant speaker without a line, and assert the source request that gives that speaker the
displaced line, with no roster update in between. Found by the revmux round `since-395a1ab3/01`.
