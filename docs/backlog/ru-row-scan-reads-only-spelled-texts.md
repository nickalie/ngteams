# The Russian row scan does not follow a variable, a field or a call's result

`crates/teams-l10n/tests/ru_rows.rs` reads a translated text only where the call spells it: a literal, a string
constant, or an `if` or `match` of those. Each other argument (`tr(filter.label())`, `tr(words)`) is on
`tests/ru_rows_unread.txt`. A new English text behind a listed site, for example a new arm of a `label()` method, gets
no check, and the Russian view shows it in English until someone adds the row.

Why not now: a token scan cannot know a receiver's type or a variable's value. Earlier versions guessed by name, and
each guess let some texts go unchecked without notice. A sound check needs type information or a runtime record.

Do: in a `test-support` build, record each `translate` miss for Russian, run the UI tests in Russian, and fail on a
miss. Or move the texts of the listed `label()`-type methods to constants, which the scan reads.

Two more gaps of the scan, with no case in the app today:

- A helper whose parameter translates counts as "its callers give the texts". When the code only passes the helper as
  a value (`.map(Self::problem_box)`), the helper has no call, so the scan does not read or list its texts.
  `passed_as_values` reports only the base functions, by a bare name.
- A `use … as alias` import keeps only the module of the item, under the alias. A call through the alias
  (`use crate::settings_view::row as setting_row; setting_row("…")`) finds no function and is not read or listed.
  A module alias (`self as x`) gives a wrong module path.
