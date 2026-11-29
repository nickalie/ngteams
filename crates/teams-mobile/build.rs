//! The Android library's 16 KB pages: Google Play takes only native libraries whose load segments are 16 KB aligned
//! (Android 15 and later run on 16 KB pages). The link argument is set here, not in `.cargo/config.toml`, because a
//! `RUSTFLAGS` in the environment replaces the config's flags.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo::rustc-cdylib-link-arg=-Wl,-z,max-page-size=16384");
    }
}
