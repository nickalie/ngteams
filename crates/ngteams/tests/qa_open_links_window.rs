//! QA of task 1046, Linux compositor/input harness: `ngteams <link>` opens a chat's, a channel's or a message's link.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_open_links_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_open_links_window: Linux compositor harness");
}
