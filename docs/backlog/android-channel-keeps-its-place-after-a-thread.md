---
worth: later
status: open
where: mobile/android/app/src/main/kotlin/com/nickalie/ngteams/ui/chats/ChatScreen.kt (`ChatScreen`, `FollowNewest`), the caller that holds the open target
added: 2026-12-11
---
# Android: "Back" from a thread opens the channel at its newest post

The phone shows a channel and the thread of one of its posts in the same place. Each target has its own list state,
keyed by the target. When the target changes, the list state of the target before goes away. Thus "Back" from a
thread opens the channel at its newest post, not at the post that the user opened. Teams returns the user to the
post.

Keep the list state of each open target across the round trip, for example with a `SaveableStateHolder` or a map of
`LazyListState` keyed by the target in the caller. Then `FollowNewest` must not scroll to the newest post when the
list comes back with a kept position, and the list must still settle, so that older posts load.
