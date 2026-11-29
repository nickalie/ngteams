//! What the facade's tests share: a made-up platform key, a config in a temporary directory and a way to wait for the
//! facade's async calls outside its runtime.

pub mod own_server;

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{Either, select};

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

/// Waits for `work` without a tokio context, as the app's executor waits for a `suspend` call.
pub fn block_on<T>(work: impl Future<Output = T>) -> T {
    futures_executor::block_on(work)
}

/// Waits for `work` as [`block_on`] does, for a minute at most: only the timer runs on a runtime of the test's own.
pub fn within<T>(work: impl Future<Output = T>) -> TestResult<T> {
    let timer = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_time()
        .build()?;
    let limit = {
        let _timer = timer.enter();
        tokio::time::sleep(Duration::from_secs(60))
    };
    match block_on(select(pin!(work), pin!(limit))) {
        Either::Left((done, _)) => Ok(done),
        Either::Right(_) => Err("no answer within a minute".into()),
    }
}
