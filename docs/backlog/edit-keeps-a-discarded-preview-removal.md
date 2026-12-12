---
worth: later
status: open
where: crates/teams-ui/src/chat_view.rs, crates/teams-ui/src/compose/link_preview.rs
added: 2026-12-12
---
# An open edit keeps a link preview removal that was deleted unsent

- **What happens.** A link preview's removal is unsent: a failed row, or one an earlier session left. The user opens
  an edit of that message. The box loads the preview as off, because `removing_previews` holds the URL. While the
  edit is open, the user deletes the removal's row with "Discard". `ChatView::removals_into_edit` only adds URLs to
  the box's `link_preview.removed` map and never takes one out, so the box keeps the URL. Saving the edit then sends
  the preview as off, which is the removal the user just discarded. The box shows no card it could turn back on. The
  user has to cancel the edit and open it again.
- **Before this.** A removal of this session that failed for good already leaves the same stale entry. "Discard" is
  a new and deliberate way to get there.
- **To do.** In `compose/link_preview.rs`, record which entries of `removed` came from
  `edit_link_previews_removed`. Have `removals_into_edit` pass the whole current set, so a URL whose removal is no
  longer on its way is taken out again. A preview the message was sent with off, or one the user removed in the box,
  stays off.

The review of task wip-discard-unsent (round 1) found this.
