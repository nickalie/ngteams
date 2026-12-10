---
worth: later
status: open
where: crates/teams-ui/src/fit.rs (Fit::level, measure_bar, measure_text), crates/teams-ui/src/calendar_view/pane.rs (fit_key)
added: 2026-12-10
---
# A new Fit layout steps through its levels for some frames

`Fit` learns, for each layout key and level, the width that the bar needs. A key that it has not seen starts at
level 0, and each frame moves it one level more compact. Thus a view or a filter change from "…" in the calendar
toolbar (a large font or Russian, a narrow window) draws a toolbar that is too wide for up to four frames before it
settles. A first choice of a tab in a narrow teams header or team settings header draws the tab row for one frame.
This occurs one time for each key, language and font. The Filter mark is in the toolbar key at all levels, but only
level 0 draws the Filter button, so a filter change from "…" also starts a new sweep.

To do: start a new key from what the last drawn key learned, and correct it at the drawn level, without a layout that
stays too compact when the new key fits at a lower level. Put each part of the key only in the levels that draw it.
The review of task 1463 (round 3) found it.
