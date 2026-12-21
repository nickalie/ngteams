//! A chat opened during a large account's first sync, in the app's window in the UI sandbox, on a small engine
//! stack. Linux only, like the other compositor harnesses.
#[cfg(target_os = "linux")]
#[path = "support/linux/first_sync_stack_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("first_sync_stack_window: Linux compositor harness");
}
