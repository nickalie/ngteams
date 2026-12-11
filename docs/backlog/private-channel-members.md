---
worth: soon
status: open
where: crates/teams-core/src/sync.rs (`keeps_members`), crates/teams-ui/src/compose.rs (`people_by_name`), crates/teams-mobile/src/chat_writes.rs (`people`)
added: 2026-12-11
---
# A private or shared channel's mention picker offers nobody

In a standard channel, the picker offers the team's roster. In a private or shared channel, the desktop and the phone
both offer the conversation's stored members. But the engine stores no members for a channel (`keeps_members` is false
for each channel), so the picker of a private or shared channel offers no person. Teams offers the channel's people.

A fix reads the channel's people: the provisioning service's members of a private channel (the own server serves
them, `crates/ngteams-server/src/teams/prov.rs`), or the thread's roster as for a chat. Make sure that a capture
shows which read the web client's picker uses. Then the test
`a_standard_channel_s_picker_offers_its_team_s_people_and_a_private_one_not_the_team_s` in `crates/teams-mobile/tests/teams.rs`
can require the channel's people, not only "not the team's".
