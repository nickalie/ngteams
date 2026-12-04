//! QA of task 1255 in the UI sandbox: Settings > Notifications and activity on the real engine and the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_notification_settings_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_notification_settings_window: Linux compositor harness");
}
