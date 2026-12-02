//! QA of task 1212 (round 1): a meeting's Reminder and Meeting started switches on its calendar card, as a user meets
//! them in the app's window over the mock, and the banner that a muted meeting chat holds back. Linux compositor
//! harness (`harness = false`: GPUI runs on the process's main thread).
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_meeting_alerts_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_meeting_alerts_window: Linux compositor harness");
}
