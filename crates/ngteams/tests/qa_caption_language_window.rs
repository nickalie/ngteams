//! QA of task 1313, Linux compositor/input harness: the card "Spoken language has been changed" in the app's call
//! window over the mock.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_caption_language_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_caption_language_window: Linux compositor harness");
}
