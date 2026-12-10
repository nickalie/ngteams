//! QA of task 1240 (round 1), Linux compositor/input harness: "Mute" and "Unmute" of a chat from its row
//! menu and its header menu, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_mute_chat_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_mute_chat_window: Linux compositor harness");
}
