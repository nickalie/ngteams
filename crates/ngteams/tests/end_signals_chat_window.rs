//! Task 1342, Linux compositor/input harness: in the chat view, SIGINT, SIGHUP and SIGTERM each quit the app as the
//! tray's Quit does, and the next app opens the same store, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_quit_gpu_setup_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main(linux::Test::ChatSignals)
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("end_signals_chat_window: Linux compositor harness");
}
