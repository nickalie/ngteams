# The card's "Remove from calendar" for a whole series deletes a series that still stands

When another organizer cancels one occurrence of a series, the card offers "Remove from calendar" with "All events in
the series". Its question says that only the cancelled events go, but the write deletes the series' master
(`teams-ui/src/calendar_view.rs`, `remove_carded`). `ngteamsctl calendar cancel --series` refuses this case.

Do: look at what browser Teams does for this case. Then either refuse the whole series when its master is not
cancelled, or remove only the cancelled occurrences.
