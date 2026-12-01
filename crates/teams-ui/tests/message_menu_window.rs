//! Linux compositor/input harness: a message's right-click menu opened with the sandbox's pointer, a reaction and
//! the keys picked from it. Cross-platform view tests are in `chat_view`.
#[cfg(target_os = "linux")]
#[path = "support/linux/message_menu_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("message_menu_window: Linux compositor harness");
}
