//! What someone presents in a meeting through Teams' content sharing (`PowerPoint` Live) rather than as a screen's
//! video, as the stage shows it: the share's place on the stage, as Teams gives it the main area with the people beside
//! it, holding the content's mark and title, who presents which deck, and where its slides show. Teams draws the slides
//! with `PowerPoint` for the web in a frame of its page (`docs/protocol/content-sharing.md`); the app draws no web
//! page in a call, so it names the share rather than showing the slides.
use super::*;
use teams_core::{ContentKind, ContentShare};
use teams_proto::chat::FileKind;

/// The share's place on the stage: the content's mark over its title (Teams' "`PowerPoint` Live" while a deck loads),
/// who presents what, and that the slides show in Teams on the web; the presenter named at its bottom left, as a
/// screen share names its sharer.
pub(super) fn presented(share: &ContentShare, presenter: SharedString, palette: Palette) -> AnyElement {
    let title_id = match share.kind {
        ContentKind::PowerPoint => "call-content-title-powerpoint",
        ContentKind::Other => "call-content-title-other",
    };
    let (title, mark) = match share.kind {
        ContentKind::PowerPoint => (
            // the product's name, as Teams keeps it in every language
            SharedString::from("PowerPoint Live"),
            crate::files::kind_icon(FileKind::PowerPoint, 56.0, "call-content-mark".to_owned()),
        ),
        ContentKind::Other => (
            SharedString::from(tr("Shared content")),
            div()
                .debug_selector(|| "call-content-mark glyph".to_owned())
                .child(
                    Glyph::PRESENTATION
                        .icon()
                        .size(px(56.0))
                        .text_color(rgb(palette.muted_foreground)),
                )
                .into_any_element(),
        ),
    };
    let what = match share.subject.as_deref() {
        Some(subject) => trf("{0} is presenting {1}", &[&presenter, &subject]),
        None => trf("{0} is presenting", &[&presenter]),
    };
    div()
        .debug_selector(|| "call-content".to_owned())
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded_lg()
        .bg(rgb(palette.surface))
        .child(
            div()
                .size_full()
                .px_6()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_center()
                .child(div().pb_2().child(mark))
                .child(
                    div()
                        .debug_selector(move || title_id.to_owned())
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.foreground))
                        .child(title),
                )
                .child(
                    div()
                        .debug_selector(|| "call-content-what".to_owned())
                        .text_sm()
                        .text_color(rgb(palette.foreground))
                        .child(what),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted_foreground))
                        .child(tr("The slides show in Teams on the web.")),
                ),
        )
        .child(
            div()
                .debug_selector(|| "call-content-presenter".to_owned())
                .absolute()
                .inset_0()
                .child(gallery::name_tag(presenter, (false, false, false), palette)),
        )
        .into_any_element()
}
