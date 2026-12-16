//! Linux compositor/input harness for calls over a restart of the audio server.
#[cfg(target_os = "linux")]
#[path = "support/linux/pipewire_restart_window.rs"]
mod linux;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("pipewire_restart_window: Linux compositor harness; use the native Windows console fixtures");
}
