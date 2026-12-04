//! The end signals quit the app as the tray's Quit does: SIGTERM (a logout, a session end, `kill`), SIGINT (Ctrl+C in
//! a terminal) and SIGHUP (the terminal or the session closes). The app then shuts every engine down, `main` calls
//! `effects::before_exit` and the process exits with status 0. When the shutdown does not end within
//! [`SHUTDOWN_LIMIT`], the run ends without it.
//!
//! The handler is async-signal-safe: it only writes the signal's number to a pipe and puts SIGTERM and SIGINT back to
//! their default action. A thread reads the pipe and sends the number to the app's foreground, which quits. Because
//! the handler resets them, a second SIGTERM or SIGINT during the shutdown ends the process at once. SIGHUP keeps the
//! handler: a closed terminal or session often sends it again, or just after a SIGTERM, and that must not kill the
//! clean quit. A signal that the process started with ignored (`nohup`, a background job) stays ignored.

use std::io::{self, Read as _};
use std::os::fd::{FromRawFd as _, OwnedFd, RawFd};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use gpui::{App, AsyncApp};

/// The signals that quit the app.
pub const END_SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];
/// The end signals that, after the first one, end the process at once.
const SECOND_ENDS: [libc::c_int; 2] = [libc::SIGTERM, libc::SIGINT];
/// The longest time from an end signal to the end of the run: an engine that does not stop must not keep the process.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);

/// The pipe's write end, for the handler; -1 before [`listen`] makes it.
static WRITE_END: AtomicI32 = AtomicI32::new(-1);
/// For each of [`END_SIGNALS`], the handler is installed (it was not ignored at the start).
static HANDLED: [AtomicBool; 3] = [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)];
/// The signals caught, from the pipe's thread; `None` when the handler could not be installed.
static CAUGHT: OnceLock<Option<async_channel::Receiver<libc::c_int>>> = OnceLock::new();

/// The app quits as the system asks it ([`crate::app::quit_as_asked`]) at the first end signal, and its run ends
/// [`SHUTDOWN_LIMIT`] later if the quit has not ended it.
pub fn quit_on_signal(cx: &mut App) {
    let Some(caught) = listen() else {
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let Ok(signal) = caught.recv().await else {
            return;
        };
        log::info!("the app quits: signal {signal}");
        cx.update(crate::app::quit_as_asked);
        cx.background_executor().timer(SHUTDOWN_LIMIT).await;
        log::warn!("the shutdown did not end within {SHUTDOWN_LIMIT:?}: the run ends without it");
        cx.update(crate::run_end::end);
    })
    .detach();
}

/// The end signals caught from now on: the first one, then each SIGHUP; the handler is installed at the first call.
pub fn listen() -> Option<async_channel::Receiver<libc::c_int>> {
    CAUGHT
        .get_or_init(|| {
            install()
                .inspect_err(|error| log::warn!("an end signal kills the app: no handler ({error})"))
                .ok()
        })
        .clone()
}

fn install() -> io::Result<async_channel::Receiver<libc::c_int>> {
    let (read_end, write_end) = pipe()?;
    let (send, caught) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("ngteams-signals".to_owned())
        .spawn(move || {
            let mut pipe = std::fs::File::from(read_end);
            let mut signal = [0_u8];
            while pipe.read_exact(&mut signal).is_ok() {
                if send.send_blocking(libc::c_int::from(signal[0])).is_err() {
                    return;
                }
            }
        })?;
    // the handler's end, open until the process ends
    WRITE_END.store(std::os::fd::IntoRawFd::into_raw_fd(write_end), Ordering::SeqCst);
    for (signal, handled) in END_SIGNALS.into_iter().zip(&HANDLED) {
        if ignored(signal)? {
            log::info!("signal {signal} stays ignored, as the process started with it");
            continue;
        }
        handled.store(true, Ordering::SeqCst);
        if !set_action(signal, caught_signal as *const () as libc::sighandler_t) {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(caught)
}

/// The process started with `signal` ignored.
fn ignored(signal: libc::c_int) -> io::Result<bool> {
    // SAFETY: an all-zero `sigaction` is valid; sigaction(2) only writes the current action into it
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: no new action is given, so this only reads
    if unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut current) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(current.sa_sigaction == libc::SIG_IGN)
}

/// A pipe with both ends close-on-exec (a restart execs the app) and a write end that never blocks the handler.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut ends: [RawFd; 2] = [-1, -1];
    // SAFETY: `ends` has room for the two descriptors that pipe(2) writes
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe(2) succeeded, so both descriptors are open and this process owns them alone
    let read_end = unsafe { OwnedFd::from_raw_fd(ends[0]) };
    // SAFETY: as for the read end
    let write_end = unsafe { OwnedFd::from_raw_fd(ends[1]) };
    for (fd, status) in [(ends[0], 0), (ends[1], libc::O_NONBLOCK)] {
        // SAFETY: `fd` is open: its `OwnedFd` above holds it
        let descriptor = unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        // SAFETY: as above
        let file = unsafe { libc::fcntl(fd, libc::F_SETFL, status) };
        if descriptor != 0 || file != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((read_end, write_end))
}

/// `handler` for `signal`, with interrupted system calls restarted; `false` when sigaction(2) failed. Async-signal-safe.
fn set_action(signal: libc::c_int, handler: libc::sighandler_t) -> bool {
    // SAFETY: an all-zero `sigaction` is valid: an empty mask, no flags
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler;
    action.sa_flags = libc::SA_RESTART;
    // SAFETY: `action` is a valid `sigaction`; the old action is not asked for
    unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) == 0 }
}

/// The handler: async-signal-safe calls only (write(2), sigaction(2)), and `errno` kept for the interrupted code.
extern "C" fn caught_signal(signal: libc::c_int) {
    let errno = errno_location();
    // SAFETY: the location of this thread's `errno` is valid for the thread's life
    let saved = unsafe { *errno };
    for (end, handled) in END_SIGNALS.into_iter().zip(&HANDLED) {
        if SECOND_ENDS.contains(&end) && handled.load(Ordering::SeqCst) {
            set_action(end, libc::SIG_DFL);
        }
    }
    let byte = u8::try_from(signal).unwrap_or_default();
    // SAFETY: the byte lives through the call; a write to a closed or -1 descriptor only fails
    let _ = unsafe { libc::write(WRITE_END.load(Ordering::SeqCst), (&raw const byte).cast(), 1) };
    // SAFETY: as above
    unsafe { *errno = saved };
}

#[cfg(target_os = "linux")]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: it only gives the address of this thread's `errno`
    unsafe { libc::__errno_location() }
}

#[cfg(target_os = "macos")]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: it only gives the address of this thread's `errno`
    unsafe { libc::__error() }
}

#[cfg(test)]
#[path = "../tests/support/end_signals.rs"]
mod tests;
