//! The notice that the call's spoken language changed by itself: the caption service heard another language, and the
//! engine changed the spoken language to it (`teams_core::LanguageSwitch`). The notice names the new language and
//! offers Undo, which sets the old one back. It goes after [`SHOWN_FOR`], on Close, or when the change is undone.
use super::*;
use gpui::{AsyncApp, Task};
use teams_core::LanguageSwitch;

/// How long the notice of a change shows.
pub const SHOWN_FOR: Duration = Duration::from_secs(12);

/// The notice's state in the stage.
#[derive(Default)]
pub(super) struct SpokenNotice {
    /// The newest change seen (its serial), so that a change shows once.
    seen: Option<u64>,
    shown: Option<LanguageSwitch>,
    hiding: Option<Task<()>>,
}

impl CallStage {
    /// Shows the notice of a new change; puts it away when the change is gone (undone, or another language chosen).
    pub(super) fn spoken_notice_seen(&mut self, cx: &mut Context<Self>) {
        let switched = self.calls.read(cx).captions().switched.clone();
        let Some(switch) = switched else {
            // serials start again in the next call
            self.spoken_notice.seen = None;
            if self.spoken_notice.shown.take().is_some() {
                self.spoken_notice.hiding = None;
                cx.notify();
            }
            return;
        };
        if self.spoken_notice.seen.is_some_and(|seen| seen >= switch.serial) {
            return;
        }
        self.spoken_notice.seen = Some(switch.serial);
        self.spoken_notice.shown = Some(switch);
        self.spoken_notice.hiding = Some(cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor().timer(SHOWN_FOR).await;
            let _ = this.update(cx, Self::spoken_notice_close);
        }));
        cx.notify();
    }

    fn spoken_notice_close(&mut self, cx: &mut Context<Self>) {
        self.spoken_notice.shown = None;
        self.spoken_notice.hiding = None;
        cx.notify();
    }

    /// The notice among the others over the stage's top, while it shows.
    pub(super) fn spoken_notice(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let switch = self.spoken_notice.shown.as_ref()?;
        let to = spoken_name(&switch.to);
        let close = selected_by(
            "call-spoken-notice-close",
            icon_button("call-spoken-notice-close", Glyph::X, "Close")
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| this.spoken_notice_close(cx))),
        );
        let undo = (!self.core.read_only()).then(|| {
            selected_by(
                "call-spoken-notice-undo",
                Button::new("call-spoken-notice-undo")
                    .label("Undo")
                    .outline()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.spoken_notice_close(cx);
                        this.ask(Ask::UndoCaptionLanguage, cx);
                    })),
            )
        });
        let to_start = NOTICE_LEAD.len();
        let line = format!("{NOTICE_LEAD}{to}{NOTICE_TAIL}");
        let bold = gpui::HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            ..gpui::HighlightStyle::default()
        };
        Some(
            div()
                .debug_selector(|| "call-spoken-notice".to_owned())
                .occlude()
                .w(px(320.0))
                .max_w_full()
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.surface))
                .text_color(rgb(palette.foreground))
                .shadow_md()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Glyph::SPEECH.icon().size(px(16.0)))
                        // without `min_w_0` a long heading pushes Close out
                        .child(
                            div()
                                .debug_selector(|| "call-spoken-notice-heading".to_owned())
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .child("Spoken language has been changed"),
                        )
                        .child(close),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette.muted_foreground))
                        .child(gpui::StyledText::new(line).with_highlights([(to_start..to_start + to.len(), bold)])),
                )
                .children(undo.map(|undo| div().pt_1().flex().justify_end().child(undo)))
                .into_any_element(),
        )
    }
}

/// Teams' words around the new language's name in the notice.
const NOTICE_LEAD: &str = "Meeting language was changed to ";
const NOTICE_TAIL: &str = ". This will change for everyone in the meeting.";

/// A spoken language's name as the caption settings list it; an unknown code stays as the service sent it.
fn spoken_name(code: &str) -> String {
    teams_proto::captions::SPOKEN_LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or_else(|| code.to_owned(), |(_, name)| (*name).to_owned())
}
