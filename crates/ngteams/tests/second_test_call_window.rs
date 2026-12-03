//! A second test call's window keeps the keyboard after the first test call's window closes, Linux compositor/input
//! harness, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/second_test_call_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("second_test_call_window: Linux compositor harness");
}
