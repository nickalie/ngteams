//! QA of task 1485 (round 1), Linux compositor/input harness: Tab and Shift+Tab close a popup menu and the
//! keyboard goes on past its opener.
#[cfg(target_os = "linux")]
#[path = "support/linux/qa_tab_menus_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("qa_tab_menus_window: Linux compositor harness");
}
