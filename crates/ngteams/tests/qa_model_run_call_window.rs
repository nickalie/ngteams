//! QA of task 1264, Linux compositor/input harness: the GPU model of the background blur in calls of some minutes
//! (blur and Smoother edges off and on many times, the camera off and on, a second call), read with
//! `ngteamsctl camera-stats`, in the app's window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_model_run_call_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_model_run_call_window: Linux compositor harness");
}
