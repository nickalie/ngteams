//! Linux compositor/input harness: a copy of several messages read back from the Wayland clipboard as plain text and
//! HTML. Cross-platform view tests are in `chat_view`.
#[cfg(target_os = "linux")]
#[path = "support/linux/copy_messages_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("copy_messages_window: Linux compositor harness");
}
