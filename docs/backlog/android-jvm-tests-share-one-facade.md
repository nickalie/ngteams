---
worth: later
status: open
where: mobile/android/app/src/test/kotlin/com/nickalie/ngteams/MobileThemeTest.kt, crates/teams-mobile/src/mobile.rs
added: 2026-11-29
---
# The JVM tests of the Android app share one facade

`Mobile.start` gives the same object to each later call in the process, whatever its `Config`. Gradle runs each JVM
test class of `:app` in its own JVM (`forkEvery = 1`), but the tests of one class share one facade: the first test
that starts it sets its data directory for the other tests of the class. `AppTest` writes the first-run switch of
typing and sets it back; its other test does not read the switches. `ConfirmAppTest` has one test: it sets the
presence switch off and confirms the first run, and it does not set them back. Thus it must stay a class with one
test. The other classes read only the defaults ("no saved choice, no accounts").

To do: before a test in a class with other tests saves a theme or adds an account, give each test an isolated facade.
For example, export `Mobile::open` to the bindings for the tests. The review of task 932 (rounds 1 and 2) found it.
