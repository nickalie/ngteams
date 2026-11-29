//! The first run's screen of the app, as on the desktop (`teams_ui::first_run`): the three writes that happen on their
//! own (typing, read receipts and the account's availability), each with its switch, and "Confirm". The switches and
//! the confirmation go to the settings file of the desktop (`teams_app::settings`), with its keys and defaults.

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
    fn of(settings: &Settings) -> Self {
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

pub(crate) fn status(file: &SettingsFile) -> FirstRunStatus {
    FirstRunStatus::of(&file.load().settings)
}

/// Saves `choices` and the confirmation; the other settings in the file stay.
pub(crate) fn confirm(file: &SettingsFile, choices: FirstRunChoices) -> Result<(), MobileError> {
    let Loaded { mut settings, problems } = file.load();
    // as on the desktop, a file that cannot be read is never written over
    if problems
        .iter()
        .any(|problem| matches!(problem, Problem::Unreadable { .. }))
    {
        return Err(MobileError::failed("settings"));
    }
    settings.send_typing = choices.send_typing;
    settings.send_read_receipts = choices.send_read_receipts;
    settings.send_presence = choices.send_presence;
    settings.first_run = FirstRunState::Confirmed;
    file.save(&settings).map_err(|_| MobileError::failed("settings"))
}
