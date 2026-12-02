//! QA of task 1198 in the UI sandbox: a user gets, changes and removes a channel's email address.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_channel_email_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_channel_email_window: Linux compositor harness");
}
