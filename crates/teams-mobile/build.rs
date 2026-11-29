//! The Android library's link arguments.
//!
//! - 16 KB pages: Google Play takes only native libraries whose load segments are 16 KB aligned (Android 15 and later
//!   run on 16 KB pages). The argument is set here, not in `.cargo/config.toml`, because a `RUSTFLAGS` in the
//!   environment replaces the config's flags.
//! - With `calls`, libwebrtc's JNI functions: libwebrtc's Java classes call its `Java_livekit_org_webrtc_*`
//!   functions, so the library must keep and export them. `webrtc-sys` emits these arguments, but Cargo gives a build
//!   script's link arguments only to its own package, so the library's build repeats them.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo::rustc-cdylib-link-arg=-Wl,-z,max-page-size=16384");
        #[cfg(feature = "calls")]
        export_webrtc_jni();
    }
}

#[cfg(feature = "calls")]
fn export_webrtc_jni() {
    if let Err(error) = webrtc_sys_build::configure_jni_symbols() {
        eprintln!("libwebrtc's JNI functions could not be exported: {error:#}");
        std::process::exit(1);
    }
}
