//! Native OS boundaries. Sensitive files use Unix modes or protected Windows ACLs, including at creation.

pub mod private;

#[cfg(windows)]
pub mod windows_security;

#[cfg(windows)]
pub mod windows_process;

#[cfg(windows)]
pub mod windows_sandbox;

#[cfg(windows)]
pub mod windows_job;

pub mod command;

#[cfg(windows)]
mod windows_command;

#[cfg(windows)]
pub mod windows_desktop;

/// The version this build shows (`--version`, `ngteamsctl status`, the diagnostics): the release's own (`0.1.0.210`),
/// set by the release workflow, or the workspace's (`0.1.0`) in every other build.
pub const VERSION: &str = match option_env!("NGTEAMS_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
