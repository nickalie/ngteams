//! QA of task 1371 (rounds 1 and 2), Linux compositor/input harness: "Leave" of a group chat from its people flyout, its row
//! menu and its header menu, and "Remove chat history", in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_leave_chat_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_leave_chat_window: Linux compositor harness");
}
