//! QA of task 1559 in the UI sandbox: Correct cleans up a dictated draft.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_speech_style_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_speech_style_window: Linux compositor harness");
}
