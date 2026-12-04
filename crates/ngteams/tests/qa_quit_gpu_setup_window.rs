//! QA of task 1330, Linux compositor/input harness: the app quits through its tray while the camera blur sets up the
//! GPU, in a call in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_quit_gpu_setup_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main(linux::Test::TrayQuit)
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_quit_gpu_setup_window: Linux compositor harness");
}
