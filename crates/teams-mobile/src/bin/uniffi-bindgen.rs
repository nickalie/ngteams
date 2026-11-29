//! `UniFFI`'s bindgen, run in library mode over a build of the library to write the Kotlin bindings that `uniffi.toml`
//! configures: `uniffi-bindgen generate --library <libteams_mobile.so> --language kotlin --out-dir <dir>`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
