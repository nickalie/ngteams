---
worth: later
status: open
where: crates/teams-mobile/src/chat.rs (`Place`, `writes_to`, `thread_oldest`, `Place::split`, `Place::shows`, `Place::replies`), crates/teams-ui/src/chat_view.rs, crates/teams-ui/src/chat_view/channel.rs, crates/teams-app
added: 2026-12-11
---
# The channel view's rules live twice: desktop and phone

The phone's channel view repeats the desktop's rules that use no GPUI: where a view is (`Place`), where its box writes,
how far back a thread's window reads, which messages a channel or a thread shows, and how a post's replies are
counted. Two copies can drift apart: a fix to which messages count as a reply can reach one client only.

Move the parts that use no GPUI into `teams-app`, as `team_colour` went to `teams_app::chat_text`: `Place`,
`writes_to(conversation, &Place)`, `split(messages, &roots, &Place)` (with the channel's own events left out) with `shows` and a
reply summary that gives the count, the repliers' MRIs and the last time. Then `teams-ui` and `teams-mobile` call them.
