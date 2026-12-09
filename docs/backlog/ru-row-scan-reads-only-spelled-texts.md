# The Russian row scan does not follow a variable, a field or a call's result

`crates/teams-l10n/tests/ru_rows.rs` reads a translated text only where the call spells it: a literal, a string
constant, or an `if` or `match` of those. Each other argument (`tr(filter.label())`, `tr(words)`) is on
`tests/ru_rows_unread.txt`. A new English text behind a listed site, for example a new arm of a `label()` method, gets
no check, and the Russian view shows it in English until someone adds the row.

Why not now: a token scan cannot know a receiver's type or a variable's value. Earlier versions guessed by name, and
each guess let some texts go unchecked without notice. A sound check needs type information or a runtime record.

Do: in a `test-support` build, record each `translate` miss for Russian, run the UI tests in Russian, and fail on a
miss. Or move the texts of the listed `label()`-type methods to constants, which the scan reads.
