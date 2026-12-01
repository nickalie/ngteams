//! QA of task 1174, Linux compositor/input harness: Ctrl+F in an open chat or channel opens Find in chat.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_chat_find_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_chat_find_window: Linux compositor harness");
}
