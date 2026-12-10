# A thread's unread mark sent again can undo its end on another client

A thread's unread mark (`PUT …/rcmetadata/<post>`, `{"chb": N}`) goes through the outbox as a chat's unread mark
does: after an unknown outcome (no answer, a 5xx) it stays pending and goes out again. A chat's mark carries its time
in `consumptionHorizonBookmark`, but a thread's mark has no time. Thus, if the first send arrived, and the user opens
the thread on another client (which sends `{"chb": 0}`) before the next send, the next send marks the thread unread
again. The user then opens the thread one more time to end it.

This is a small risk. It needs an unknown outcome and an action on another client while the resends of this run get
no answer. A thread's mark goes out again with no attempt limit (5 s, then doubled up to 30 s), so this window can
be as long as an outage. To fail a thread's mark after an unknown outcome is worse: an offline mark or its end is lost, and the
view does not see the failure (task #1244, review rounds 1 and 2 tried this and went back).

A fix reads the thread's `rcmetadata` (`GET v1/users/<mri>/conversations/<channel>/rcmetadata`) before a resend and
sends again only when the thread's entry has no change (`lu`) after the row was queued, as the outbox checks a
message post. Add an outbox test: the first send arrives with no answer, the read shows `chb: 0` set later, and the
row is not sent again.
