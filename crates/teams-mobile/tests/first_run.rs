//! The first run's screen through the facade: the desktop's defaults, each switch saved as it changes, then "Confirm"
//! writes the switches and the confirmation to the desktop's settings file; a file that cannot be read is never written
//! over, and when it cannot be read at the start the choices hold in memory for the run.

#[expect(dead_code, reason = "this binary needs no own server")]
mod support;

use std::fs;

use support::{TestResult, block_on, config, xor_platform};
use teams_app::settings::{FirstRunState, Settings, SettingsFile};
use teams_mobile::{FirstRunChoices, FirstRunStatus, Mobile, MobileError};
use teams_theme::THEMES;

fn settings_file(dir: &tempfile::TempDir) -> SettingsFile {
    SettingsFile::new(dir.path().join("files/data/settings.toml"))
}

const CHOICES: FirstRunChoices = FirstRunChoices {
    send_typing: false,
    send_read_receipts: true,
    send_presence: false,
};

#[test]
fn before_a_confirmation_the_screen_waits_with_the_desktop_defaults() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let defaults = Settings::default();
    assert_eq!(
        block_on(mobile.first_run()),
        FirstRunStatus {
            confirmed: false,
            choices: FirstRunChoices {
                send_typing: defaults.send_typing,
                send_read_receipts: defaults.send_read_receipts,
                send_presence: defaults.send_presence,
            },
            held: false,
        }
    );
    assert!(!settings_file(&dir).path().exists(), "a read writes nothing");
    Ok(())
}

#[test]
fn confirm_writes_the_switches_and_keeps_the_other_settings() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut saved = Settings::default();
    saved.appearance.follow_system = false;
    saved.appearance.theme = THEMES[3].key;
    settings_file(&dir).save(&saved)?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    block_on(mobile.confirm_first_run(CHOICES))?;

    assert_eq!(
        block_on(mobile.first_run()),
        FirstRunStatus {
            confirmed: true,
            choices: CHOICES,
            held: false,
        }
    );
    let loaded = settings_file(&dir).load();
    assert_eq!(loaded.problems, []);
    let settings = loaded.settings;
    assert_eq!(settings.first_run, FirstRunState::Confirmed);
    assert_eq!(
        (
            settings.send_typing,
            settings.send_read_receipts,
            settings.send_presence
        ),
        (false, true, false)
    );
    assert_eq!(settings.appearance.theme, THEMES[3].key);
    assert!(!settings.appearance.follow_system);
    Ok(())
}

#[test]
fn a_switch_is_saved_before_the_confirmation_and_a_new_screen_shows_it() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    block_on(mobile.choose_first_run(CHOICES))?;

    let reopened = Mobile::open(&config(&dir, xor_platform()))?;
    assert_eq!(
        block_on(reopened.first_run()),
        FirstRunStatus {
            confirmed: false,
            choices: CHOICES,
            held: false,
        }
    );
    assert_eq!(settings_file(&dir).load().settings.first_run, FirstRunState::Waiting);
    Ok(())
}

#[test]
fn a_settings_file_that_cannot_be_read_is_not_written_over_and_the_choices_hold_for_the_run() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = settings_file(&dir).path().to_owned();
    fs::create_dir_all(dir.path().join("files/data"))?;
    fs::write(&path, "not = [toml")?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    block_on(mobile.choose_first_run(CHOICES))?;
    assert_eq!(
        block_on(mobile.first_run()),
        FirstRunStatus {
            confirmed: false,
            choices: CHOICES,
            held: true,
        }
    );
    block_on(mobile.confirm_first_run(CHOICES))?;

    assert_eq!(fs::read_to_string(&path)?, "not = [toml");
    assert_eq!(
        block_on(mobile.first_run()),
        FirstRunStatus {
            confirmed: true,
            choices: CHOICES,
            held: true,
        }
    );
    let next_run = Mobile::open(&config(&dir, xor_platform()))?;
    assert!(!block_on(next_run.first_run()).confirmed);
    Ok(())
}

#[test]
fn a_read_error_after_the_first_read_fails_the_change_and_a_retry_saves_it() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = settings_file(&dir).path().to_owned();
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    assert!(!block_on(mobile.first_run()).held);
    // a directory in place of the file: each read of it fails
    fs::create_dir_all(&path)?;

    assert_eq!(
        block_on(mobile.choose_first_run(CHOICES)),
        Err(MobileError::Failed {
            kind: "settings".to_owned()
        })
    );
    assert!(path.is_dir(), "the change is not written over what could not be read");

    fs::remove_dir(&path)?;
    block_on(mobile.choose_first_run(CHOICES))?;
    assert_eq!(
        block_on(mobile.first_run()),
        FirstRunStatus {
            confirmed: false,
            choices: CHOICES,
            held: false,
        }
    );
    Ok(())
}

#[test]
fn a_settings_file_that_cannot_be_written_fails() -> TestResult {
    let dir = tempfile::tempdir()?;
    // a directory with a file in it where the save puts its temporary file: no write can replace it, even as root
    let blocked = dir
        .path()
        .join(format!("files/data/settings.toml.{}.tmp", std::process::id()));
    fs::create_dir_all(&blocked)?;
    fs::write(blocked.join("keep"), "")?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    let failed = block_on(mobile.confirm_first_run(CHOICES));

    assert_eq!(
        failed,
        Err(MobileError::Failed {
            kind: "settings".to_owned()
        })
    );
    assert!(!settings_file(&dir).path().exists());
    assert_eq!(
        block_on(mobile.choose_first_run(CHOICES)),
        Err(MobileError::Failed {
            kind: "settings".to_owned()
        })
    );
    Ok(())
}
