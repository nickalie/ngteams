//! QA of tasks 1192 and 1204, Linux compositor/input harness: a copy of several messages keeps each sender and time,
//! in a 1:1 chat, a group chat, a channel and a thread, takes each message whole on mouse-up (at most 30), copies each
//! kind of row as Teams does, and words its times in the locale, in the app's window over the mock.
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
