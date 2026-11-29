//! The first run's screen of the app, as on the desktop (`teams_ui::first_run`): the three writes that happen on their
//! own (typing, read receipts and the account's availability), each with its switch, and "Confirm". The switches and
//! the confirmation go to the settings file of the desktop (`teams_app::settings`), with its keys and defaults. Each
//! switch is saved when it changes, as on the desktop, so a new activity shows the switches as the user left them.

use std::sync::{Mutex, PoisonError};

use teams_app::settings::{FirstRunState, Loaded, Problem, Settings, SettingsFile};

use crate::error::MobileError;

/// The three switches of the first run's screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FirstRunChoices {
    pub send_typing: bool,
    pub send_read_receipts: bool,
    pub send_presence: bool,
}

/// The first run's screen as the settings file keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FirstRunStatus {
    /// The user confirmed the screen: each of the three goes as its switch says.
    pub confirmed: bool,
    /// The switches as saved, or the defaults of the desktop before the first confirmation.
    pub choices: FirstRunChoices,
}

impl FirstRunStatus {
    pub(crate) fn of(settings: &Settings) -> Self {
        Self {
            confirmed: settings.first_run == FirstRunState::Confirmed,
            choices: FirstRunChoices {
                send_typing: settings.send_typing,
                send_read_receipts: settings.send_read_receipts,
                send_presence: settings.send_presence,
            },
        }
    }
}

/// The first run's settings: the settings file, or, while that file cannot be read, a copy held in memory for this run
/// (as the desktop's `SettingsModel` holds it), so that the file the user wrote is never written over.
#[derive(Debug)]
pub(crate) struct FirstRun {
    file: SettingsFile,
    held: Mutex<Option<Settings>>,
}

impl FirstRun {
    pub(crate) fn new(file: SettingsFile) -> Self {
        Self {
            file,
            held: Mutex::new(None),
        }
    }

    pub(crate) fn status(&self) -> FirstRunStatus {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.as_ref() {
            Some(settings) => FirstRunStatus::of(settings),
            None => FirstRunStatus::of(&self.file.load().settings),
        }
    }

    /// Saves `choices` while the screen waits: they stay when the screen shows again before "Confirm".
    pub(crate) fn choose(&self, choices: FirstRunChoices) -> Result<(), MobileError> {
        self.change(|settings| choices.apply(settings))
    }

    /// Saves `choices` and the confirmation; the other settings in the file stay.
    pub(crate) fn confirm(&self, choices: FirstRunChoices) -> Result<(), MobileError> {
        self.change(|settings| {
            choices.apply(settings);
            settings.first_run = FirstRunState::Confirmed;
        })
    }

    fn change(&self, change: impl FnOnce(&mut Settings)) -> Result<(), MobileError> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(settings) = held.as_mut() {
            change(settings);
            return Ok(());
        }
        let Loaded { mut settings, problems } = self.file.load();
        change(&mut settings);
        if problems
            .iter()
            .any(|problem| matches!(problem, Problem::Unreadable { .. }))
        {
            *held = Some(settings);
            return Ok(());
        }
        self.file.save(&settings).map_err(|_| MobileError::failed("settings"))
    }
}

impl FirstRunChoices {
    fn apply(self, settings: &mut Settings) {
        settings.send_typing = self.send_typing;
        settings.send_read_receipts = self.send_read_receipts;
        settings.send_presence = self.send_presence;
    }
}
