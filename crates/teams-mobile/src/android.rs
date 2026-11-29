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

use std::ffi::{CString, c_char, c_int, c_void};

use jni::sys::{JNI_ERR, JNI_VERSION_1_6, JavaVM, jint};
use jni::{Env, jni_sig, jni_str};

/// Why the load failed.
#[derive(Debug, thiserror::Error)]
enum LoadError {
    #[error("JNI: {0}")]
    Jni(#[from] jni::errors::Error),
    #[error("the process has no application")]
    NoApplication,
    #[cfg(feature = "calls")]
    #[error(
        "libwebrtc's Android context init failed (its ContextUtils class or its initialize method is missing, or \
         initialize threw)"
    )]
    Webrtc,
}

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

const ANDROID_LOG_ERROR: c_int = 6;

/// Called by the Java VM when `System.loadLibrary` loads the library. The load fails when the process has no
/// application or libwebrtc's init fails, so the app stops at its start. The verifier only keeps the context here: a
/// missing verifier package in the APK shows only at the first certificate check.
#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(vm: *mut JavaVM, _reserved: *mut c_void) -> jint {
    if vm.is_null() {
        return JNI_ERR;
    }
    // SAFETY: the Java VM calls `JNI_OnLoad` with its own valid `JavaVM`, which lives as long as the process.
    let vm = unsafe { jni::JavaVM::from_raw(vm) };
    match vm.attach_current_thread(init) {
        Ok(()) => JNI_VERSION_1_6,
        Err(error) => {
            log_failure(&error);
            JNI_ERR
        }
    }
}

/// The logger does not exist yet at the load, and the VM reports only `JNI_ERR`, so the cause goes to logcat.
fn log_failure(error: &LoadError) {
    let Ok(text) = CString::new(format!("the library's load failed: {error}")) else {
        return;
    };
    // SAFETY: both strings are valid and NUL-terminated for the length of the call.
    unsafe { __android_log_write(ANDROID_LOG_ERROR, c"teams_mobile".as_ptr(), text.as_ptr()) };
}

fn init(env: &mut Env) -> Result<(), LoadError> {
    let application = env
        .call_static_method(
            jni_str!("android/app/ActivityThread"),
            jni_str!("currentApplication"),
            jni_sig!("()Landroid/app/Application;"),
            &[],
        )?
        .l()?;
    if application.is_null() {
        return Err(LoadError::NoApplication);
    }
    #[cfg(feature = "calls")]
    init_webrtc(env, &application)?;
    rustls_platform_verifier::android::init_with_env(env, application)?;
    Ok(())
}

/// libwebrtc's Android init. libwebrtc takes the older `jni` crate's types, so the same VM and context pass to it as
/// raw pointers.
#[cfg(feature = "calls")]
fn init_webrtc(env: &Env, application: &jni::objects::JObject) -> Result<(), LoadError> {
    let raw = env.get_java_vm()?.get_raw();
    // SAFETY: `raw` is the process's valid `JavaVM`, from the VM that called `JNI_OnLoad`.
    let vm = unsafe { jni_webrtc::JavaVM::from_raw(raw.cast()) }
        .map_err(|_| LoadError::Jni(jni::errors::Error::NullPtr("the Java VM")))?;
    // SAFETY: `application` is a valid local reference of this thread's frame, used only during this call.
    let context = unsafe { jni_webrtc::objects::JObject::from_raw(application.as_raw().cast()) };
    if libwebrtc::android::initialize_android_context(&vm, &context) {
        Ok(())
    } else {
        Err(LoadError::Webrtc)
    }
}
