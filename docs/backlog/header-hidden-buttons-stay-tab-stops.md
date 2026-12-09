---
worth: later
status: open
where: crates/teams-ui/src/shell.rs (`pane_header_hidable`, `pane_header_after`)
added: 2026-12-09
---
# A chat header's hidden buttons stay Tab stops

In a narrow chat header, the clip of the header's start hides a group chat's pencil, the apps "+" and the buttons
after the title (a bot's tabs). Only the clip hides them. Each button keeps its focus handle, so Tab can move the
focus to a button that the user cannot see, and Enter opens it.

To do: take a hidden button out of the tab order. The layout decides when a button is hidden, so the view must read
the measured bounds of the start (for example from a canvas in the previous frame) before it sets the tab stops. The
review of task 1394 (round 2) found this.
