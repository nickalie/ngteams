//! QA of task 1553, Linux compositor/input harness: text in a channel's posts, in a card in a channel and in a chat,
//! and in a thread's reply is selected with the pointer and copied with Ctrl+C and the right-click Copy, in the app's
//! window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_channel_text_select_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_channel_text_select_window: Linux compositor harness");
}
