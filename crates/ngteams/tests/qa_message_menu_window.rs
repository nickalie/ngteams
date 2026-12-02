//! QA of task 1201 (round 1), Linux compositor/input harness: a right click on a message opens its menu, in a 1:1
//! chat, a channel and a thread, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_message_menu_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_message_menu_window: Linux compositor harness");
}
