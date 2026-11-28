# The card's "Remove from calendar" for a whole series deletes a series that still stands

When another organizer cancels one occurrence of a series, the card offers "Remove from calendar" with "All events in
the series". Its question says that only the cancelled events go, but the write deletes the series' master
(`teams-ui/src/calendar_view.rs`, `remove_carded`). The same occurs for an own series with one occurrence cancelled:
its card's Delete for "All events in the series" deletes the master, but the master's card cancels it with the note.
`ngteamsctl calendar cancel --series` reads the master and removes it as the master's card does.

Do: look at what browser Teams does for this case. Then decide the removal from the master's state, or remove only the
cancelled occurrences.
