# The Russian row scan does not read a local closure's call

`crates/teams-l10n/tests/ru_rows.rs` does not know a closure that a `let` names (`let item = |glyph, label| …`). A
call of it resolves by its name, as each other call does. If a crate function of that name and parameter count is in
scope, the call is read as a call of that function. If one is only somewhere in the crate, the scan lists the
arguments that it translates, also when the closure does not translate them (`item(Glyph::LIST)`). If no crate
function has that name and parameter count, the scan does not read or list the call: a new
`with_who("{0} mentioned you")` without a Russian row passes. The only notice is the closure body's translated site
(`trf(template, …)`), which `tests/ru_rows_unread.txt` lists one time for all the calls of the closure.

Why not now: two review rounds made closures scoped local functions, and each version had new scope cases (a closure
in its own initializer, a closure in an inner block). The lead decided that the scan is a best-effort guard, so the
simpler form stays.

Do: when the scan gets type information or a runtime record (see `ru-row-scan-reads-only-spelled-texts.md`), read a
closure call as a helper call. Until then, a closure that translates a literal text can be a `fn`, which the scan
reads.
