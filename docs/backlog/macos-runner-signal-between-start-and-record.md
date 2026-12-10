# The macOS lab runner can miss a process that a signal interrupts at its start

`scripts/run-lab-macos.py` ends a run on TERM, INT or its deadline with an exception from the signal handler, and the
run's `finally` stops the processes in its `started` list. If that exception comes after the fork of the credential
broker or the app, and before `started.append` records it, the process is not in the list. The run's end then does not
stop it, `holder.pid` does not name it, and `--stop` cannot find it. The app window then stays on the Mac's console.
The srv server does not have this gap: the runner finds it by its command line (`srv_pid`), not by a record.

This is a small risk. The window is some milliseconds for each start, and the signal must come in it. The review of
task #1403 (round 2) found it. That round blocked the signals around each start with `pthread_sigmask`, and each
child cleared the mask again in `preexec_fn`. The redesign before round 3 removed this, because it added more code
than the risk is worth.

A fix stops each process of the run in the `finally` by its parent instead of by the list: each child of the runner
other than the srv server (`pgrep -P <runner pid>`), with its descendants. Add a test where the signal comes between a
`Popen` and its record, and the run's end stops that process.
