//! QA of task 1189 in the UI sandbox: a web address in a message shows as a link.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_url_links_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_url_links_window: Linux compositor harness");
}
