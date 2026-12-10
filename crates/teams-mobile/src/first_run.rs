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
    /// The settings file could not be read when the app started: it is not written over, and the switches and the
    /// confirmation hold only until the app closes.
    pub held: bool,
}

impl FirstRunStatus {
    pub(crate) fn of(settings: &Settings, held: bool) -> Self {
        Self {
            confirmed: settings.first_run == FirstRunState::Confirmed,
            choices: FirstRunChoices {
                send_typing: settings.send_typing,
                send_read_receipts: settings.send_read_receipts,
                send_presence: settings.send_presence,
            },
            held,
        }
    }
}

/// Where the first run's settings go, decided at the first read of the file, as the desktop's `SettingsModel` decides
/// it at its start.
#[derive(Debug)]
enum Mode {
    Unread,
    File,
    /// The file could not be read: a copy in memory for this run, so that the file the user wrote is never written
    /// over.
    Held(Box<Settings>),
}

/// The first run's settings: the settings file, or a copy held in memory for this run (see [`Mode`]).
#[derive(Debug)]
pub(crate) struct FirstRun {
    file: SettingsFile,
    mode: Mutex<Mode>,
}

impl FirstRun {
    pub(crate) fn new(file: SettingsFile) -> Self {
        Self {
            file,
            mode: Mutex::new(Mode::Unread),
        }
    }

    pub(crate) fn status(&self) -> FirstRunStatus {
        let mut mode = self.mode.lock().unwrap_or_else(PoisonError::into_inner);
        let read = self.read_once(&mut mode);
        match (&*mode, read) {
            (Mode::Held(settings), _) => FirstRunStatus::of(settings, true),
            (_, Some(settings)) => FirstRunStatus::of(&settings, false),
            (_, None) => FirstRunStatus::of(&self.file.load().settings, false),
        }
    }

    /// Whether read receipts go now: the screen was confirmed, and its switch is on.
    pub(crate) fn sends_read_receipts(&self) -> bool {
        let status = self.status();
        status.confirmed && status.choices.send_read_receipts
    }

    /// Whether typing goes now: the screen was confirmed, and its switch is on.
    pub(crate) fn sends_typing(&self) -> bool {
        let status = self.status();
        status.confirmed && status.choices.send_typing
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
        let mut mode = self.mode.lock().unwrap_or_else(PoisonError::into_inner);
        self.read_once(&mut mode);
        if let Mode::Held(settings) = &mut *mode {
            change(settings);
            return Ok(());
        }
        let Loaded { mut settings, problems } = self.file.load();
        if problems.iter().any(unreadable) {
            // it was read at the start: a later read error can pass, and a retry then saves
            return Err(MobileError::failed("settings"));
        }
        change(&mut settings);
        self.file.save(&settings).map_err(|_| MobileError::failed("settings"))
    }

    /// Decides the mode at the first read; the settings of that read when they come from the file.
    fn read_once(&self, mode: &mut Mode) -> Option<Settings> {
        if !matches!(mode, Mode::Unread) {
            return None;
        }
        let Loaded { settings, problems } = self.file.load();
        if problems.iter().any(unreadable) {
            *mode = Mode::Held(Box::new(settings));
            return None;
        }
        *mode = Mode::File;
        Some(settings)
    }
}

fn unreadable(problem: &Problem) -> bool {
    matches!(problem, Problem::Unreadable { .. })
}

impl FirstRunChoices {
    fn apply(self, settings: &mut Settings) {
        settings.send_typing = self.send_typing;
        settings.send_read_receipts = self.send_read_receipts;
        settings.send_presence = self.send_presence;
    }
}
