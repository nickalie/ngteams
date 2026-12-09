# The Russian row scan reads a local closure's call as a guess

`crates/teams-l10n/tests/ru_rows.rs` does not know a closure that a `let` names (`let item = |glyph, label| …`). A
call of it resolves as an unknown helper: the scan lists the arguments that the crate's functions of the same name
translate, and the closure body's `tr(label)` is on `tests/ru_rows_unread.txt`. Some listed lines name an argument
that the closure does not translate (`item(Glyph::LIST)`), and a closure call's literal text is listed, not read.

Why not now: no text goes unchecked without notice, because the closure body's translated site is listed. Two review
rounds made closures scoped local functions, and each version had new scope cases (a closure in its own initializer,
a closure in an inner block). The lead decided that the scan is a best-effort guard, so the simpler, noisier form
stays.

Do: when the scan gets type information or a runtime record (see `ru-row-scan-reads-only-spelled-texts.md`), read a
closure call as a helper call. Until then, a closure that translates a literal text can be a `fn`, which the scan
reads.
