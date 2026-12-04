---
worth: later
status: open
where: crates/teams-ui/src/notify/rules.rs, crates/teams-ui/src/notify.rs, crates/teams-ui/src/meeting_alert.rs
added: 2026-12-04
---
# Some Teams notification options are shown and saved, but the client does not obey them

The settings page reads, shows and writes these options. No notifier, meeting alert or call code reads them:

- **Always allow urgent and priority contact notifications** (`allow_urgent`). "Mute all" also stops an urgent
  message and a message from a priority contact.
- **Play sounds with urgent and priority contact notifications** and its sound (`urgent_sounds`, `urgent_sound`).
  The urgent sound plays only as a preview on the settings page.
- **Show meeting join bar** (`meeting_join_bar`). The client has no join bar that the option can control.
- **Likes and reactions** (`likes`). A reaction never shows a banner, at each level.

To do:

- Capture in browser Teams how a message carries its importance (urgent, important) and how Teams knows a priority
  contact. No capture shows them now, so the client cannot read them.
- Then let an urgent or priority message pass `rules::banners_now` while `mute_all && allow_urgent`, and play
  `NamedSound::Urgent(urgent_sound)` while `urgent_sounds` is on.
- Capture the reaction banner of Teams and the meeting join bar. Then build them and obey `likes` and
  `meeting_join_bar`.
