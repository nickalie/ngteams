---
worth: later
status: open
where: crates/teams-ui/src/chat_view.rs, crates/teams-core/src/engine.rs
added: 2026-12-09
---
# A preview removal right after a sent edit can write the links from before the edit

"Remove URL preview" (×) sends the message's whole `links` list, copied from the stored message at the click
(`Engine::remove_link_preview`). The close mark is hidden while an edit of the message is in the compose box or not
sent (`ChatView::links_changing`). After the service took the edit and before the sync stores it, the close mark is
shown again. A click in that short time sends the links as they were before the edit.

To do: know when the store shows a sent edit. The outbox row does not keep the version of the message that the
service gave the edit, so the view cannot tell this now. Then keep the close mark hidden until then. The review of
task 1209 (round 2) found this.
