---
worth: later
status: open
where: crates/teams-ui/src/chat_view.rs, crates/teams-core/src/engine.rs
added: 2026-12-09
---
# A preview removal right after a sent edit can write the links from before the edit; a lost removal hides the close mark

"Remove URL preview" (×) sends the message's whole `links` list, copied from the stored message at the click
(`Engine::remove_link_preview`). The close mark is hidden while an edit of the message is in the compose box or not
sent (`ChatView::links_changing`). After the service took the edit and before the sync stores it, the close mark is
shown again. A click in that short time sends the links as they were before the edit.

To do: know when the store shows a sent edit. The outbox row does not keep the version of the message that the
service gave the edit, so the view cannot tell this now. Then keep the close mark hidden until then. The review of
task 1209 (round 2) found this.

A related case: a removal whose answer was lost (a 5xx or a transport error) fails with an unknown outcome
(`teams_core::outcome_unknown`). The view counts it as on its way (`sending::removals_on_their_way`), because it may
have taken the preview off. If it did not arrive, later syncs still show the preview, and the close mark of that
message stays hidden, also after a restart, until an edit of the message. The same knowledge solves it: when a sync
newer than the failure stores the message with the preview on, the removal did not arrive. The review of task 1209
(round 4) found this.
