---
worth: later
status: open
where: crates/ngteams/tests/support/linux/qa_channel_text_select_window.rs (double_click_copy), crates/ui-sandbox/src/input.rs
added: 2026-12-21
---
# The double-clicks of the channel text-select e2e test often do not select

The review of task 1553 (loop 1571, round 1) found this minor item. In the UI sandbox, many double-clicks of
`qa_channel_text_select_window` give no selection after eight tries. `double_click_copy` then only notes it, so the
"a double-click copies the word" checks can all become notes and the run still passes.

The cause is not a slow host: a test of a frame-time rule recorded misses when the slowest frame took only 8 to 29 ms.
Thus the two sandbox clicks often do not reach the app as one double-click, for a different reason. To do: find why
(the virtual pointer's event times, the press and release order, or the GPUI Wayland click count), make the
sandbox double-click reliable, then make a miss a finding. A child verb that reports the `click_count` of the last
left press would let the test tell a host fault from an app fault.
