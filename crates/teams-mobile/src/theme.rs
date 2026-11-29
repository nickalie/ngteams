//! The theme catalog for the app: the same constants as the desktop's (`teams-theme`), read at run time, so the two
//! cannot drift and the same keys mean the same themes.

use teams_theme::{Palette, THEMES, ThemeSpec};

/// One theme, its colours as `0xAARRGGBB` (opaque).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ThemeRecord {
    /// The key that the settings keep.
    pub key: String,
    pub name: String,
    pub dark: bool,
    /// Whether the panes float as rounded, shadowed sheets; off (High Contrast), everything is flat with borders.
    pub depth: bool,
    pub background: u32,
    pub foreground: u32,
    pub muted_foreground: u32,
    pub surface: u32,
    pub border: u32,
    pub brand: u32,
    pub brand_hover: u32,
    pub brand_active: u32,
    pub on_brand: u32,
    pub hover: u32,
    pub selected: u32,
    pub selection: u32,
    pub rail: u32,
    pub mention: u32,
    pub frame_start: u32,
    pub frame_end: u32,
    pub on_frame: u32,
    pub accent: u32,
}

const OPAQUE: u32 = 0xff00_0000;

impl ThemeRecord {
    pub(crate) fn of(theme: &ThemeSpec) -> Self {
        let Palette {
            background,
            foreground,
            muted_foreground,
            surface,
            border,
            brand,
            brand_hover,
            brand_active,
            on_brand,
            hover,
            selected,
            selection,
            rail,
            mention,
            frame_start,
            frame_end,
            on_frame,
            accent,
            depth,
        } = theme.palette;
        Self {
            key: theme.key.to_owned(),
            name: theme.name.to_owned(),
            dark: theme.dark,
            depth,
            background: OPAQUE | background,
            foreground: OPAQUE | foreground,
            muted_foreground: OPAQUE | muted_foreground,
            surface: OPAQUE | surface,
            border: OPAQUE | border,
            brand: OPAQUE | brand,
            brand_hover: OPAQUE | brand_hover,
            brand_active: OPAQUE | brand_active,
            on_brand: OPAQUE | on_brand,
            hover: OPAQUE | hover,
            selected: OPAQUE | selected,
            selection: OPAQUE | selection,
            rail: OPAQUE | rail,
            mention: OPAQUE | mention,
            frame_start: OPAQUE | frame_start,
            frame_end: OPAQUE | frame_end,
            on_frame: OPAQUE | on_frame,
            accent: OPAQUE | accent,
        }
    }
}

/// Every built-in theme, in the desktop picker's order.
#[uniffi::export]
#[must_use]
pub fn themes() -> Vec<ThemeRecord> {
    THEMES.iter().map(ThemeRecord::of).collect()
}
