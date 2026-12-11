//! What bounds a Microsoft sign-in page, on every platform: the hosts it may reach ([`hosts`]), the rules that sort
//! its requests ([`classify`]), the host gate that is its network's only way out ([`egress`]), the log of each
//! decision ([`decisions`]) and the guard of a page that a platform view shows ([`page`]). The desktop's window
//! (`teams-signin`) and the phone app's `WebView` use the same bound.

pub mod classify;
pub mod decisions;
pub mod egress;
pub mod hosts;
pub mod page;

/// Whether the offline test bounds were compiled in (`SignInHosts::for_tests`). Production ngteams refuses such a
/// build.
#[must_use]
pub const fn test_support_enabled() -> bool {
    cfg!(feature = "test-support")
}
