---
worth: later
status: open
where: scripts/bench-camera-call.sh
added: 2026-12-23
---
# Camera bench: a calling socket can go down between its check and the call

That client then does not ring, and the bench stops with `srv-camN didn't answer`. No run showed this: the sockets
are on loopback. The cost is one lost run, not a wrong measurement. If it occurs, start the call again.
