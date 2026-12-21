# Correct can leave an empty line where it removed a line of filler words

A Shift+Enter line break in a paragraph goes to the Correct tool as its own `<xN/>` marker, and
`Encoded::decode` (`crates/teams-ui/src/message_correct/draft.rs`) puts back each marker. When the tool removes a
line that holds only filler words ("Hi team / um / can you review it"), the two line breaks around it come next to
each other, and the proposal shows an empty line. The effect is cosmetic, and the user sees the proposal before
sending.

If it occurs often, let `decode` remove a line break that the answer put at the start of a block or next to another
line break, when the draft did not have them next to each other.
