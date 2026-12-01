//! QA of task 1192 (round 1), Linux compositor/input harness: a copy of several messages keeps each sender and time,
//! in a 1:1 chat, a group chat, a channel and a thread, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_copy_messages_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_copy_messages_window: Linux compositor harness");
}
