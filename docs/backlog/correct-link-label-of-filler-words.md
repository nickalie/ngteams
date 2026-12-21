# Correct cannot remove a link whose text is only filler words

The Correct prompt (`crates/teams-ui/src/message_correct/prompt.rs`) lets a marker inside a line become empty only when
it wraps only filler words. The tool cannot see which markers are links, and `Encoded::decode`
(`crates/teams-ui/src/message_correct/draft.rs`) refuses a link with no text. Thus a link whose text is only filler
words ("um" as a link) makes the answer unusable, and the user gets no correction. The draft does not change.

This is not a real risk now: a dictated draft does not put a link on a filler word. If it occurs, let `decode` keep the
original text of a link that the answer emptied, or give the tool the list of link markers.
