use std::sync::atomic::Ordering;

use super::{END_SIGNALS, WRITE_END, listen};

fn disposition(signal: libc::c_int) -> libc::sighandler_t {
    // SAFETY: an all-zero `sigaction` is valid; sigaction(2) only writes the current action into it
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: no new action is given, so this only reads
    let read = unsafe { libc::sigaction(signal, std::ptr::null(), &raw mut current) };
    assert_eq!(read, 0);
    current.sa_sigaction
}

// One test: the handler is installed once in the process, and it resets the signals at the first one.
#[test]
fn the_first_end_signal_is_sent_to_the_app_and_a_second_one_ends_the_process() {
    let caught = listen().expect("the handler");
    for signal in END_SIGNALS {
        assert_ne!(disposition(signal), libc::SIG_DFL, "signal {signal}");
    }
    let write_end = WRITE_END.load(Ordering::SeqCst);
    // SAFETY: only reads the descriptor's flags
    let flags = unsafe { libc::fcntl(write_end, libc::F_GETFD) };
    assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
    // SAFETY: only reads the descriptor's status flags
    let status = unsafe { libc::fcntl(write_end, libc::F_GETFL) };
    assert_eq!(status & libc::O_NONBLOCK, libc::O_NONBLOCK);

    // SAFETY: the handler above is installed for SIGHUP, so the test process does not end
    assert_eq!(unsafe { libc::raise(libc::SIGHUP) }, 0);
    assert_eq!(caught.recv_blocking(), Ok(libc::SIGHUP));
    for signal in END_SIGNALS {
        assert_eq!(disposition(signal), libc::SIG_DFL, "signal {signal}");
    }
    assert!(listen().is_some_and(|again| again.is_empty()));
}
