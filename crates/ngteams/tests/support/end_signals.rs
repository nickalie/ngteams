use std::sync::atomic::Ordering;

use super::{END_SIGNALS, WRITE_END, listen, set_action};

fn disposition(signal: libc::c_int) -> libc::sighandler_t {
    // SAFETY: an all-zero `sigaction` is valid; sigaction(2) only writes the current action into it
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: no new action is given, so this only reads
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut current) };
    assert_eq!(read, 0);
    current.sa_sigaction
}

fn handler_is_installed(signal: libc::c_int) -> bool {
    ![libc::SIG_DFL, libc::SIG_IGN].contains(&disposition(signal))
}

fn assert_write_end_is_close_on_exec_and_non_blocking() {
    let write_end = WRITE_END.load(Ordering::SeqCst);
    // SAFETY: only reads the descriptor's flags
    let flags = unsafe { libc::fcntl(write_end, libc::F_GETFD) };
    assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
    // SAFETY: only reads the descriptor's status flags
    let status = unsafe { libc::fcntl(write_end, libc::F_GETFL) };
    assert_eq!(status & libc::O_NONBLOCK, libc::O_NONBLOCK);
}

/// SIGHUP to this process, and its number received.
fn hang_up(caught: &async_channel::Receiver<libc::c_int>) {
    assert!(handler_is_installed(libc::SIGHUP));
    // SAFETY: the handler is installed for SIGHUP, so the test process does not end
    assert_eq!(unsafe { libc::raise(libc::SIGHUP) }, 0);
    assert_eq!(caught.recv_blocking(), Ok(libc::SIGHUP));
}

// One test: the handler is installed once in the process, and the lib's tests that launch the app do not install it.
#[test]
fn the_first_end_signal_is_sent_to_the_app_a_second_one_ends_the_process_and_sighup_stays_caught() {
    // as `nohup` or a background job starts the app; the other two as a plain start, whatever the test process got
    assert!(set_action(libc::SIGINT, libc::SIG_IGN));
    assert!(set_action(libc::SIGTERM, libc::SIG_DFL));
    assert!(set_action(libc::SIGHUP, libc::SIG_DFL));
    let caught = listen().expect("the handler");
    assert_eq!(disposition(libc::SIGINT), libc::SIG_IGN);
    assert!(handler_is_installed(libc::SIGTERM));
    assert!(handler_is_installed(libc::SIGHUP));
    assert_write_end_is_close_on_exec_and_non_blocking();

    hang_up(&caught);
    assert_eq!(disposition(libc::SIGTERM), libc::SIG_DFL);
    assert_eq!(disposition(libc::SIGINT), libc::SIG_IGN);
    assert!(handler_is_installed(libc::SIGHUP));
    hang_up(&caught);
    assert!(listen().is_some_and(|again| again.is_empty()));

    for signal in END_SIGNALS {
        assert!(set_action(signal, libc::SIG_DFL));
    }
}
