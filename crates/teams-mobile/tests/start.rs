//! The process's facade: the first start makes it and installs the diagnostic log, a later start gives the same one.
//! Alone in its test binary, since the facade and the log are once per process.

#[expect(dead_code, reason = "this binary needs only the config")]
mod support;

use std::sync::Arc;

use support::{TestResult, config, xor_platform};
use teams_mobile::Mobile;

#[test]
fn a_second_start_gives_the_first_facade() -> TestResult {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let first = Mobile::start(config(&dir, xor_platform()))?;
    let second = Mobile::start(config(&other, xor_platform()))?;
    assert!(Arc::ptr_eq(&first, &second));
    log::info!("a line of the facade's test");
    assert!(teams_log::installed().is_some());
    assert!(dir.path().join("logs").is_dir());
    Ok(())
}
