//! How a notification shows on this computer (Settings > Notifications and activity > Display), as Teams keeps it on
//! the device and not on the server: how long it stays, where on the screen it shows and how big it is. A file
//! without a key keeps Teams' default for it (5 seconds, bottom right, comfy).

use toml::{Table, Value};

use super::{Problem, keys};

macro_rules! choice {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident => ($key:literal, $label:literal)),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name {
            #[default]
            $($(#[$vdoc])* $variant),+
        }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            /// Its name in the file.
            #[must_use]
            pub fn key(self) -> &'static str {
                match self { $(Self::$variant => $key),+ }
            }

            /// What the settings view calls it, in Teams' words.
            #[must_use]
            pub fn label(self) -> &'static str {
                teams_l10n::tr(match self { $(Self::$variant => $label),+ })
            }

            fn from_key(key: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|choice| choice.key() == key)
            }
        }
    };
}

choice!(
    /// "Dismiss notifications after this amount of time".
    DismissAfter {
        FiveSeconds => ("5s", "5 seconds (Default)"),
        SevenSeconds => ("7s", "7 seconds"),
        FifteenSeconds => ("15s", "15 seconds"),
        ThirtySeconds => ("30s", "30 seconds"),
        OneMinute => ("1m", "1 minute"),
        FiveMinutes => ("5m", "5 minutes"),
    }
);

choice!(
    /// "Position on the screen".
    ToastPosition {
        BottomRight => ("bottom-right", "Bottom right"),
        TopRight => ("top-right", "Top right"),
        BottomLeft => ("bottom-left", "Bottom left"),
        TopLeft => ("top-left", "Top left"),
    }
);

choice!(
    /// "Size".
    ToastSize {
        Comfy => ("comfy", "Comfy"),
        Compact => ("compact", "Compact"),
    }
);

impl DismissAfter {
    /// How long a notification stays.
    #[must_use]
    pub fn duration(self) -> std::time::Duration {
        let seconds = match self {
            Self::FiveSeconds => 5,
            Self::SevenSeconds => 7,
            Self::FifteenSeconds => 15,
            Self::ThirtySeconds => 30,
            Self::OneMinute => 60,
            Self::FiveMinutes => 300,
        };
        std::time::Duration::from_secs(seconds)
    }
}

impl ToastPosition {
    /// Whether it is at the screen's top.
    #[must_use]
    pub fn top(self) -> bool {
        matches!(self, Self::TopRight | Self::TopLeft)
    }

    /// Whether it is at the screen's left.
    #[must_use]
    pub fn left(self) -> bool {
        matches!(self, Self::BottomLeft | Self::TopLeft)
    }
}

/// The three choices together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToastSettings {
    pub dismiss: DismissAfter,
    pub position: ToastPosition,
    pub size: ToastSize,
}

/// Takes one of the three keys into `toasts`.
pub(super) fn take(toasts: &mut ToastSettings, key: &str, value: &Value) -> Result<(), Problem> {
    let text = value.as_str();
    match key {
        keys::NOTIFICATION_DISMISS => {
            toasts.dismiss = text.and_then(DismissAfter::from_key).ok_or(Problem::BadValue {
                key: keys::NOTIFICATION_DISMISS,
                why: "not one of 5s, 7s, 15s, 30s, 1m, 5m",
            })?;
        }
        keys::NOTIFICATION_POSITION => {
            toasts.position = text.and_then(ToastPosition::from_key).ok_or(Problem::BadValue {
                key: keys::NOTIFICATION_POSITION,
                why: "not one of bottom-right, top-right, bottom-left, top-left",
            })?;
        }
        _ => {
            toasts.size = text.and_then(ToastSize::from_key).ok_or(Problem::BadValue {
                key: keys::NOTIFICATION_SIZE,
                why: "not one of comfy, compact",
            })?;
        }
    }
    Ok(())
}

/// The three choices into the file's table.
pub(super) fn render(toasts: ToastSettings, table: &mut Table) {
    for (key, value) in [
        (keys::NOTIFICATION_DISMISS, toasts.dismiss.key()),
        (keys::NOTIFICATION_POSITION, toasts.position.key()),
        (keys::NOTIFICATION_SIZE, toasts.size.key()),
    ] {
        table.insert(key.to_owned(), Value::String(value.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_teams_defaults() {
        let toasts = ToastSettings::default();
        assert_eq!(toasts.dismiss.label(), "5 seconds (Default)");
        assert_eq!(toasts.dismiss.duration(), std::time::Duration::from_secs(5));
        assert_eq!(toasts.position, ToastPosition::BottomRight);
        assert_eq!(toasts.size, ToastSize::Comfy);
    }

    #[test]
    fn every_choice_goes_through_the_file() {
        for (dismiss, position) in DismissAfter::ALL.iter().zip(ToastPosition::ALL.iter().cycle()) {
            let toasts = ToastSettings {
                dismiss: *dismiss,
                position: *position,
                size: ToastSize::Compact,
            };
            let mut table = Table::new();
            render(toasts, &mut table);
            let mut taken = ToastSettings::default();
            for (key, value) in &table {
                take(&mut taken, key, value).unwrap();
            }
            assert_eq!(taken, toasts);
        }
    }

    #[test]
    fn a_bad_value_is_reported_and_the_default_kept() {
        let mut taken = ToastSettings::default();
        for key in [
            keys::NOTIFICATION_DISMISS,
            keys::NOTIFICATION_POSITION,
            keys::NOTIFICATION_SIZE,
        ] {
            assert!(matches!(
                take(&mut taken, key, &Value::String("huge".to_owned())),
                Err(Problem::BadValue { .. })
            ));
        }
        assert_eq!(taken, ToastSettings::default());
        assert!(ToastPosition::TopLeft.top() && ToastPosition::TopLeft.left());
        assert!(!ToastPosition::BottomRight.top() && !ToastPosition::BottomRight.left());
    }
}
