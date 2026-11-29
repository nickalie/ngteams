//! The theme catalog for the app: the desktop's constants as records, and the theme that the saved appearance shows.

#[expect(dead_code, reason = "this binary needs no own server")]
mod support;

use support::{TestResult, block_on, config, xor_platform};
use teams_app::settings::{Settings, SettingsFile};
use teams_mobile::{Mobile, themes};
use teams_theme::{DARK_KEY, LIGHT_KEY, THEMES};

#[test]
fn the_records_are_the_desktop_themes_with_opaque_colours() {
    let records = themes();
    assert_eq!(records.len(), THEMES.len());
    for (record, theme) in records.iter().zip(THEMES.iter()) {
        assert_eq!((record.key.as_str(), record.name.as_str()), (theme.key, theme.name));
        assert_eq!((record.dark, record.depth), (theme.dark, theme.palette.depth));
        assert_eq!(record.background, 0xff00_0000 | theme.palette.background);
        assert_eq!(record.brand, 0xff00_0000 | theme.palette.brand);
        assert_eq!(record.accent, 0xff00_0000 | theme.palette.accent);
    }
    assert!(records.iter().any(|record| !record.depth), "High Contrast draws flat");
}

#[test]
fn the_active_theme_follows_the_saved_appearance() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    assert_eq!(block_on(mobile.active_theme(false)).key, LIGHT_KEY);
    assert_eq!(block_on(mobile.active_theme(true)).key, DARK_KEY);

    let mut settings = Settings::default();
    settings.appearance.follow_system = false;
    settings.appearance.theme = THEMES[4].key;
    SettingsFile::new(dir.path().join("files/data/settings.toml")).save(&settings)?;
    assert_eq!(block_on(mobile.active_theme(false)).key, THEMES[4].key);
    assert_eq!(block_on(mobile.active_theme(true)).key, THEMES[4].key);
    Ok(())
}
