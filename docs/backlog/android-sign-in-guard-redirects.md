---
worth: later
added: 2026-12-11
---
# The phone's sign-in guard does not see subresource redirects

The phone app's sign-in page (`SignInActivity`, `PageGuardClient`) asks the facade's guard about each request in
`WebViewClient.shouldInterceptRequest` and about each navigation in `shouldOverrideUrlLoading`. A subresource load
that the server redirects goes to the next hop without a second `shouldInterceptRequest`: the `WebView` follows the
redirect itself. The guard does not decide or log that hop.

The host gate (the `WebView`'s proxy) still bounds it: a hop off the account's host bound gets no tunnel, and the gate
logs each connection. A hop on the bound to an unclassified endpoint goes through.

This is the same kind of gap as on the desktop ([webkit-sign-in-guard-redirects.md](webkit-sign-in-guard-redirects.md)).

What could close it, not tried:
- an inspecting egress guard in the host gate (TLS termination), as for the desktop;
- a fetch of each subresource in `shouldInterceptRequest` that follows redirects by hand. A review advised against it:
  it changes cookies, CORS and the request's headers.
