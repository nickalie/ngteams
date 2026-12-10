---
worth: later
status: open
where: crates/teams-ui/src/teams_page.rs (header), crates/teams-ui/src/manage_team.rs (header), crates/teams-ui/tests/qa_l10n_ru_fit.rs
added: 2026-12-10
---
# Minor items of the tabs dropdown in the teams headers

The review of task 1463 (round 4) found these items. All are minor.

1. Focus can go to a dropdown button that the frame does not draw. The tabs dropdown button in the teams header and
   in the team settings header has no persistent focus handle, so its handle comes from keyed state. Two paths give
   focus to the button in a frame that does not draw it: the close of an open dropdown when the header widens, and
   the first choice of a tab from the dropdown (a new fit key draws level 0 for one frame). Then no element has focus
   until the user clicks. To do: give the button a handle from the view's `tabs` handles, and when the header widens,
   focus the row of the chosen tab.
2. No test checks that the team settings dropdown closes when its header widens. To do: in the narrow team settings
   header test, open `manage-tabs-menu`, make the window wide and then narrow again, and assert that the menu does not
   show.
3. No test checks that the header fit key holds the chosen tab. The fault shows only in a band of a few pixels. To do:
   find the width where the header drops its tab row with "Pending invites" chosen, pick "Teams", and assert that the
   tab row shows.
