//! QA of task 1226, Linux compositor/input harness: background blur in a call (off and on, the camera off and on, the
//! call ended and the app quit with blur on), in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_blur_call_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_blur_call_window: Linux compositor harness");
}
