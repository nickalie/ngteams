//! Task 1342, Linux compositor/input harness: SIGTERM quits the app as the tray's Quit does, in a call with blur on,
//! during and after the GPU setup, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_quit_gpu_setup_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main(linux::Test::Sigterm)
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("sigterm_quit_window: Linux compositor harness");
}
