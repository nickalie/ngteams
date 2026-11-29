//! What the facade's tests share: a made-up platform key, a config in a temporary directory and a way to wait for the
//! facade's async calls outside its runtime.

pub mod own_server;

use std::future::Future;
use std::sync::Arc;

use teams_mobile::{Config, Platform, PlatformError};

pub type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A made-up key: it flips each byte, so a sealed file never holds the plain secret.
pub struct Xor;

impl Platform for Xor {
    fn seal(&self, plain: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        Ok(plain.into_iter().map(|byte| byte ^ 0x5a).collect())
    }

    fn open(&self, sealed: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        self.seal(sealed)
    }
}

pub fn xor_platform() -> Arc<dyn Platform> {
    Arc::new(Xor)
}

/// The facade's config in `dir`.
pub fn config(dir: &tempfile::TempDir, platform: Arc<dyn Platform>) -> Config {
    Config {
        files_dir: dir.path().join("files").display().to_string(),
        log_dir: dir.path().join("logs").display().to_string(),
        platform,
    }
}

/// Waits for `work` on a runtime of the test's own, as the app's executor waits for a `suspend` call.
#[expect(clippy::panic, reason = "a test without its runtime cannot run")]
pub fn block_on<T>(work: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    match runtime {
        Ok(runtime) => runtime.block_on(work),
        Err(error) => panic!("the test's runtime: {error}"),
    }
}
