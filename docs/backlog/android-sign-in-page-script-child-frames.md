---
worth: later
added: 2026-12-11
---
# The phone's page script and a new child frame's first window: not tested

The phone app's sign-in page adds the page script (`teams_app::signin_bound::page::PAGE_SCRIPT`) with
`WebViewCompat.addDocumentStartJavaScript`. The `WebView` gives the script to each frame asynchronously. Possibly, a
script on an admitted host can create a child iframe and use its first `about:blank` window (its
`RTCPeerConnection`, for example) before the page script runs in that window. Then WebRTC's UDP goes past the proxy
and the host gate. This comes from a read of Chromium's code. Nobody ran it on a device.

Only the script of an admitted host (Entra or the account's identity provider) that tries to go around the lock can
do this.

What to do first: make the made-up Entra's page (`crates/teams-mobile/tests/support/fake_entra.rs`) report
`typeof` of `RTCPeerConnection` and `WebSocket` in a new child iframe's window, and run `MicrosoftSignInE2eTest` on
the emulator. If they are defined, record the gap in the docs of `PAGE_SCRIPT` and `SignInActivity`. A wrapper on the
`contentWindow` getter is not sufficient: `window.frames[i]` gives the same window.
