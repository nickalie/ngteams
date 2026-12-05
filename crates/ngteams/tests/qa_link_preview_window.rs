//! Linux compositor/input harness: a link's preview in the compose box and on the sent message, as a user types and
//! sends it in the app's window.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_link_preview_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_link_preview_window: Linux compositor harness; the teams-ui view tests cover the preview elsewhere");
}
