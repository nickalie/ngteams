---
worth: later
status: open
where: crates/teams-ui/src/call_stage.rs (`CallStage::share_button`)
added: 2026-12-10
---
# The doc of the Share button's focus handle says too much

The review of task 1485 (round 4) found this minor item. The doc of `share_button` says that the Share flyout gives the
keys back to the Share button. This is true only when the Share button opens the flyout. When the `OpenShareCall`
shortcut opens it, `share_shortcut` gives the control that had the focus as the opener, and Escape and Tab give the keys
back to that control. To do: change the doc to "Share's button: the flyout opened from it gives the keys back to it."
