---
worth: later
status: open
where: mobile/android/app/src/test/kotlin/com/nickalie/ngteams/MobileThemeTest.kt, crates/teams-mobile/src/mobile.rs
added: 2026-11-29
---
# The JVM tests of the Android app share one facade

`Mobile.start` gives the same object to each later call in the process, whatever its `Config`. Gradle runs all JVM
test classes of `:app` in one JVM. Thus the first test that starts the facade sets its data directory for all the
tests. `MobileThemeTest` gives its own temporary folders, but they apply only if it runs first. The tests pass today,
because each test reads only the defaults ("no saved choice, no accounts").

To do: before a JVM test saves a theme or adds an account, give the tests an isolated facade. For example, export
`Mobile::open` to the bindings for the tests, or run each such test class in its own JVM (`forkEvery = 1`). The
review of task 932 (round 1) found it.
