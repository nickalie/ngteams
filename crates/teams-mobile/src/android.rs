//! The library's load on Android. The app loads it once with `System.loadLibrary("teams_mobile")` before its first
//! FFI call: JNA's own load does not call [`JNI_OnLoad`]. At the load, the library initializes what needs the Java
//! side of the process:
//!
//! - the platform's TLS verifier (`rustls-platform-verifier`): every HTTPS request and the Trouter socket verify the
//!   server's certificate through Android's trust store, which needs the app's context and class loader;
//! - with `calls`, libwebrtc's Android init (`initialize_android_context`): its JVM, its class loader and its context.
//!
//! The load happens in the app's process after its `Application` exists, so the context is the process's application.
//! The class loader is the one of the class that loads the library: the app's, with the verifier's and libwebrtc's
//! Java classes.

use std::ffi::c_void;

use jni::errors::Error;
use jni::sys::{JNI_ERR, JNI_VERSION_1_6, JavaVM, jint};
use jni::{Env, jni_sig, jni_str};

/// Called by the Java VM when `System.loadLibrary` loads the library. A failed init fails the load, so the app stops
/// at its start, not at its first HTTPS request.
#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(vm: *mut JavaVM, _reserved: *mut c_void) -> jint {
    if vm.is_null() {
        return JNI_ERR;
    }
    // SAFETY: the Java VM calls `JNI_OnLoad` with its own valid `JavaVM`, which lives as long as the process.
    let vm = unsafe { jni::JavaVM::from_raw(vm) };
    match vm.attach_current_thread(init) {
        Ok(()) => JNI_VERSION_1_6,
        Err(_) => JNI_ERR,
    }
}

fn init(env: &mut Env) -> Result<(), Error> {
    let application = env
        .call_static_method(
            jni_str!("android/app/ActivityThread"),
            jni_str!("currentApplication"),
            jni_sig!("()Landroid/app/Application;"),
            &[],
        )?
        .l()?;
    if application.is_null() {
        return Err(Error::NullPtr("the application"));
    }
    #[cfg(feature = "calls")]
    init_webrtc(env, &application)?;
    rustls_platform_verifier::android::init_with_env(env, application)
}

/// libwebrtc's Android init. libwebrtc takes the older `jni` crate's types, so the same VM and context pass to it as
/// raw pointers.
#[cfg(feature = "calls")]
fn init_webrtc(env: &Env, application: &jni::objects::JObject) -> Result<(), Error> {
    let raw = env.get_java_vm()?.get_raw();
    // SAFETY: `raw` is the process's valid `JavaVM`, from the VM that called `JNI_OnLoad`.
    let vm = unsafe { jni_webrtc::JavaVM::from_raw(raw.cast()) }.map_err(|_| Error::NullPtr("the Java VM"))?;
    // SAFETY: `application` is a valid local reference of this thread's frame, used only during this call.
    let context = unsafe { jni_webrtc::objects::JObject::from_raw(application.as_raw().cast()) };
    if libwebrtc::android::initialize_android_context(&vm, &context) {
        Ok(())
    } else {
        Err(Error::NullPtr("libwebrtc's Android context"))
    }
}
