---
worth: later
status: open
where: crates/teams-ui/src/chat_view.rs (cards_element), crates/teams-ui/tests/chat_view/app_cards.rs
added: 2026-12-21
---
# No test for the app-card tint of a text message in a selection over several messages

The review of task 1553 (round 4) found this minor item. `cards_element` shows the app cards of a text message as
selected only when the selection is in that one message (`!chat.selection.takes_whole()`). Only the unit assertions
on `takes_whole` check this rule; no view test draws the card. To do: in a `chat_view` test with
`app_card_message()`, select from the previous message to the end of the card message and assert that the card text
is not drawn in the selection colour; then select only in the card and assert that it is. This needs a debug selector
on the selected run of a card text, as the `selected-words-*` selectors that `copy_messages.rs` checks.
