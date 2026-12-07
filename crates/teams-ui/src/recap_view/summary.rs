//! The recap's AI summary pane ([`crate::recap_summary`]): offered with what it sends where, made with its progress and
//! Cancel, shown as Fathom lays a summary out without times (a click on a point plays the recording from its moment),
//! copied, and sent to the
//! meeting's chat after a preview the user confirms.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Local};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Disableable as _, Sizable as _};
use teams_core::Action;
use teams_proto::chat::MessageText;
use teams_proto::recap::RecapPart;

use super::{Pane, Post, Read, RecapView, centred, event_row, spinner};
use crate::clock;
use crate::icons::{Glyph, Spinning as _, icon_button, selected_by};
use crate::keyboard;
use crate::l10n::{dates, plural, tr, trf};
use crate::local_ai::{AiChoice, Backend, Failure, Tools, Work};
use crate::recap::local_line_of;
use crate::recap_summary::{self, Input, Made, Point, RecapSummary, State, Step, Topic, cache_key, stamp};
use crate::rich_text::{self, Mentions};
use crate::theme::Palette;

/// What the pane says of a part without a transcript.
pub const NO_TRANSCRIPT: &str = "There's nothing to summarize: this recording has no transcript.";
/// What the pane says of a call transcribed alone whose transcript Teams has nothing of (`docs/protocol/recap.md`).
pub const NO_TEAMS_TRANSCRIPT: &str = "There's nothing to summarize: Teams has no transcript of this call to read.";
/// What the pane says of a transcript in which nobody spoke.
pub const EMPTY_TRANSCRIPT: &str = "There's nothing to summarize: the transcript is empty.";
/// What the pane says when the transcript couldn't be read.
pub const TRANSCRIPT_UNREAD: &str = "The transcript couldn't be loaded, so there's nothing to summarize yet.";
/// What a summary that couldn't be made says first.
pub const SUMMARY_FAILED: &str = "The summary couldn't be made.";
/// The note once the summary was sent.
pub const SENT: &str = "Sent the summary to the meeting chat.";
/// The note once the summary was copied.
pub const COPIED: &str = "Copied the summary.";
/// The tooltip of a summary point that plays the recording from its moment.
const PLAY_FROM_HERE: &str = "Play from here";

impl RecapView {
    /// The shown part's summary, kept by its recording (made when first asked for, followed while the view lives).
    pub fn summary(&mut self, cx: &mut Context<Self>) -> Option<Entity<RecapSummary>> {
        let key = cache_key(self.part()?)?;
        if let Some((summary, _)) = self.summaries.get(&key) {
            return Some(summary.clone());
        }
        let dir = self
            .settings
            .as_ref()
            .and_then(|settings| settings.read(cx).summaries_dir());
        let summary = RecapSummary::of(&key, dir, cx);
        let watched = cx.observe(&summary, |_, _, cx| cx.notify());
        self.summaries.insert(key, (summary.clone(), watched));
        Some(summary)
    }

    /// The pane shown beside the recording: the transcript while the AI features are off; else the one picked, else
    /// the AI summary once one was asked for (made, being made or failed) or when the part has no transcript, else the
    /// transcript.
    pub fn pane(&mut self, cx: &mut Context<Self>) -> Pane {
        if !crate::local_ai::enabled(cx) {
            return Pane::Transcript;
        }
        if let Some(pane) = self.pane {
            return pane;
        }
        if self.part().is_some_and(|part| part.transcript.is_none()) {
            return Pane::AiSummary;
        }
        let asked = self
            .summary(cx)
            .is_some_and(|summary| !matches!(summary.read(cx).state(), State::Idle));
        if asked { Pane::AiSummary } else { Pane::Transcript }
    }

    /// Shows `pane`.
    pub fn show_pane(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.pane = Some(pane);
        cx.notify();
    }

    /// The pill that shows `pane`, one of the drawn `order`: a tab list's tab, as Teams' are, so only the shown one is a
    /// tab stop and the arrows move to the others.
    pub(super) fn pill(
        &self,
        pane: Pane,
        shown: Pane,
        order: &[Pane],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> keyboard::Stop {
        let chosen = shown == pane;
        let key = pill_key(pane);
        let element = div()
            .id(key)
            .debug_selector(move || format!("{key}{}", if chosen { " shown" } else { "" }))
            .h(px(32.0))
            .px_3()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_full()
            .border_1()
            .cursor_pointer()
            .border_color(rgb(if chosen { palette.brand } else { palette.border }))
            .bg(rgb(if chosen { palette.selected } else { palette.surface }))
            .text_sm()
            .text_color(rgb(if chosen { palette.brand } else { palette.foreground }))
            .when(chosen, |pill| pill.font_weight(FontWeight::SEMIBOLD))
            .when(pane == Pane::AiSummary, |pill| {
                pill.child(Glyph::SPARKLES.icon().size(px(14.0)))
            })
            .child(tr(match pane {
                Pane::AiSummary => "AI summary",
                Pane::Transcript => "Transcript",
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.show_pane(pane, cx)));
        // a shown pane without a pill leaves the first pill the group's stop
        let takes_tab = chosen || (!order.contains(&shown) && order.first() == Some(&pane));
        let order = order.to_vec();
        let element = element.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            this.pill_arrow(pane, &order, event, window, cx);
        }));
        keyboard::stop(key, element, palette)
            .handle(&self.keys.get(key, cx))
            .tab_stop(takes_tab)
    }

    /// An arrow key on `pane`'s pill: the pane it moves to shows, and its pill takes the focus.
    fn pill_arrow(
        &mut self,
        pane: Pane,
        order: &[Pane],
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = order.iter().position(|drawn| *drawn == pane).unwrap_or(0);
        let Some(to) = keyboard::step(event, order.len(), at).and_then(|to| order.get(to).copied()) else {
            return;
        };
        cx.stop_propagation();
        self.show_pane(to, cx);
        self.keys.get(pill_key(to), cx).focus(window, cx);
    }

    /// Scrolls the summary to the point that took the focus, once each time one takes it: Tab doesn't scroll by itself.
    pub(super) fn reveal_point(&mut self, window: &Window, cx: &App) {
        let focused = (0..self.point_rows.len()).find(|index| self.keys.get(&point_key(*index), cx).is_focused(window));
        if focused == self.revealed {
            return;
        }
        self.revealed = focused;
        if let Some(row) = focused.and_then(|index| self.point_rows.get(index)) {
            self.summary_scroll.scroll_to_item(*row);
        }
    }

    /// The tool the settings pick for summaries.
    fn summary_choice(&self, cx: &Context<Self>) -> AiChoice {
        self.settings.as_ref().map_or_else(AiChoice::default, |settings| {
            settings.read(cx).settings().recap_summarizer.clone()
        })
    }

    /// The session's day and span, as the recap's top row says it, in English: it goes into the AI brief, the posted
    /// summary and the clipboard, which stay in the meeting's own words whatever the interface's language.
    fn when(&self, cx: &Context<Self>) -> Option<String> {
        crate::recap::local_line_in(
            crate::l10n::Language::English,
            self.parts()?,
            &self.session(),
            clock::cycle(cx),
        )
    }

    /// What the summary is made from: the shown part's transcript and the meeting's brief; `None` before the
    /// transcript was read.
    fn summary_input(&self, cx: &Context<Self>) -> Option<Input> {
        let transcript = self.transcript()?;
        // the part's place among its session's, as the parts' row names it
        let session = self.session();
        let position = session.iter().position(|&index| index == self.selected)?;
        let part = (session.len() > 1).then_some((position + 1, session.len()));
        let when = self.when(cx);
        let brief = recap_summary::brief(&self.title, when.as_deref(), part, &transcript.turns);
        Some(Input::of(&transcript.turns, brief))
    }

    /// Generate (or Regenerate): the shown part's summary made by the tool the settings pick.
    pub fn summarize(&mut self, cx: &mut Context<Self>) {
        if !crate::local_ai::enabled(cx) {
            return;
        }
        let Some(input) = self.summary_input(cx).filter(|input| !input.is_empty()) else {
            return;
        };
        let choice = self.summary_choice(cx);
        if let Some(summary) = self.summary(cx) {
            summary.update(cx, |summary, cx| summary.start(choice, input, cx));
        }
        self.pane = Some(Pane::AiSummary);
        cx.notify();
    }

    /// Cancel (or, after a failure, Dismiss): the summary being made stopped.
    pub fn cancel_summary(&mut self, cx: &mut Context<Self>) {
        if let Some(summary) = self.summary(cx) {
            summary.update(cx, RecapSummary::cancel);
        }
    }

    /// Try again after a tool was missing: the tools looked for again, then the summary made.
    pub fn find_tools_and_summarize(&mut self, cx: &mut Context<Self>) {
        Tools::look_again(cx);
        self.summarize(cx);
    }

    /// The summary made for the shown part.
    fn made(&mut self, cx: &mut Context<Self>) -> Option<Made> {
        match self.summary(cx)?.read(cx).state() {
            State::Done(made) => Some(made.clone()),
            State::Idle | State::Running { .. } | State::Failed(_) => None,
        }
    }

    /// Copy: the summary as Markdown on the clipboard.
    pub fn copy_summary(&mut self, cx: &mut Context<Self>) {
        let Some(made) = self.made(cx) else { return };
        let when = self.when(cx);
        let text = recap_summary::plain(&made, &self.title, when.as_deref());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.note = Some(COPIED.into());
        cx.notify();
    }

    /// Send to chat: the message previewed, waiting for the user to send it.
    pub fn preview_summary(&mut self, cx: &mut Context<Self>) {
        if self.core.read_only() || self.made(cx).is_none() {
            return;
        }
        self.sending = Some(Post::Preview);
        cx.notify();
    }

    /// The preview's Cancel.
    pub fn close_preview(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.sending, Some(Post::Sending)) {
            self.sending = None;
            cx.notify();
        }
    }

    /// The summary as the message the meeting's chat gets.
    fn summary_message(&mut self, cx: &mut Context<Self>) -> Option<teams_proto::chat::RichText> {
        let made = self.made(cx)?;
        let when = self.when(cx);
        let link = self.link();
        Some(recap_summary::chat_message(
            &made,
            &self.title,
            when.as_deref(),
            link.as_deref(),
        ))
    }

    /// The preview's Send: the summary posted to the meeting's chat, as one of the account's messages.
    pub fn send_summary(&mut self, cx: &mut Context<Self>) {
        if self.core.read_only() || !matches!(self.sending, Some(Post::Preview | Post::Failed(_))) {
            return;
        }
        let Some(rich) = self.summary_message(cx) else { return };
        let text = match MessageText::new(rich, std::iter::empty()) {
            Ok(text) => text,
            Err(error) => {
                self.sending = Some(Post::Failed(trf("This summary can't be sent: {0}", &[&error])));
                cx.notify();
                return;
            }
        };
        let reply = self.core.write(Action::Send {
            conversation: self.conversation.clone(),
            text,
        });
        self.sending = Some(Post::Sending);
        cx.spawn(async move |this, cx| {
            let answer = reply.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(_) => {
                        this.sending = None;
                        this.note = Some(SENT.into());
                    }
                    Err(error) => this.sending = Some(Post::Failed(trf("The summary wasn't sent: {0}", &[&error]))),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A moment of the summary clicked: the recording plays from there; a part without one shows its transcript there.
    pub fn seek_summary(&mut self, at: u64, window: &mut Window, cx: &mut Context<Self>) {
        let at = Duration::from_secs(at);
        if self.part().is_some_and(|part| part.recording.is_some()) {
            self.play_from(at, cx);
            return;
        }
        self.pane = Some(Pane::Transcript);
        // the point goes with the summary pane; the keyboard goes on from the pane shown
        self.keys.get(pill_key(Pane::Transcript), cx).focus(window, cx);
        if let Some(transcript) = self.transcript() {
            let spoken = transcript.spoken_at(at).or_else(|| {
                transcript
                    .turns
                    .iter()
                    .position(|turn| turn.start >= at)
                    .map(|turn| (turn, 0))
            });
            if let Some(spoken) = spoken {
                self.scroll
                    .scroll_to_item(crate::recap::row_of(&transcript.turns, spoken));
            }
            self.spoken = spoken;
        }
        cx.notify();
    }
}

/// The parts of the pane.
impl RecapView {
    /// The AI summary pane for the shown part.
    pub(super) fn summary_pane(&mut self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let location = self.part().and_then(|part| part.transcript.clone());
        let Some(location) = location else {
            let unread = self.part().is_some_and(RecapPart::is_unread_transcript);
            let words = if unread { NO_TEAMS_TRANSCRIPT } else { NO_TRANSCRIPT };
            return state(Glyph::SPARKLES, words, None, palette);
        };
        match self.transcripts.get(&location) {
            None | Some(Read::Reading) => return centred(spinner(palette), palette).into_any_element(),
            Some(Read::Failed) => return state(Glyph::CIRCLE_ALERT, TRANSCRIPT_UNREAD, None, palette),
            Some(Read::Shown { transcript, .. }) if transcript.turns.iter().all(|turn| turn.paragraphs.is_empty()) => {
                return state(Glyph::SPARKLES, EMPTY_TRANSCRIPT, None, palette);
            }
            Some(Read::Shown { .. }) => {}
        }
        let Some(summary) = self.summary(cx) else {
            return state(Glyph::SPARKLES, NO_TRANSCRIPT, None, palette);
        };
        match summary.read(cx).state().clone() {
            State::Idle => self.offer(palette, cx),
            State::Running {
                backend,
                label,
                stage,
                started,
            } => running((backend, &label), &stage.words(), started, palette, cx),
            State::Failed(failure) => failed(&failure, palette, cx),
            State::Done(made) => self.summary_shown(&made, palette, cx),
        }
    }

    /// What a summary is, what it sends where, and Generate; without a tool, how to get one.
    fn offer(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let choice = self.summary_choice(cx);
        let picked = crate::local_ai::pick(&choice.tool, cx);
        let action = match &picked {
            Ok(_) => selected_by(
                "recap-summary-generate",
                Button::new("recap-summary-generate")
                    .icon(Glyph::SPARKLES.icon())
                    .label(tr("Generate summary"))
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| this.summarize(cx))),
            )
            .into_any_element(),
            Err(_) => selected_by(
                "recap-summary-find-tools",
                Button::new("recap-summary-find-tools")
                    .label(tr("Try again"))
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.find_tools_and_summarize(cx))),
            )
            .into_any_element(),
        };
        let privacy = match &picked {
            Ok(picked) if picked.backend.is_cli() => trf(
                "The transcript goes to {0} ({1}) on this computer, which sends it to {2}. Pick the tool in Settings \
                 > Calls.",
                &[
                    &picked.backend.tool(),
                    &picked.backend.label_of(Work::Summary, &choice.model),
                    &picked.backend.provider(),
                ],
            ),
            Ok(picked) => trf(
                "The transcript goes to {0} ({1}), which runs the model on its server. Pick the provider in Settings \
                 > Calls.",
                &[&picked.name, &picked.backend.label_of(Work::Summary, &choice.model)],
            ),
            Err(failure @ Failure::NotInstalled(None)) => format!("{}{}", failure.message(), failure.install_hint()),
            Err(failure @ Failure::NotInstalled(_)) => trf(
                "{0} Install Claude Code (claude) or the Codex CLI (codex), then try again.",
                &[&failure.message()],
            ),
            Err(failure) => failure.message(),
        };
        div()
            .debug_selector(|| "recap-summary-offer".to_owned())
            .flex_1()
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(badge(Glyph::SPARKLES, palette))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Summarize this meeting")),
            )
            .child(
                div()
                    .max_w(px(340.0))
                    .text_center()
                    .text_sm()
                    .text_color(rgb(palette.muted_foreground))
                    .child(tr(
                        "Get its purpose, key takeaways, the topics discussed and next steps with their owners.",
                    )),
            )
            .child(action)
            .child(privacy_note(privacy, palette))
            .into_any_element()
    }

    /// A summary made: what made it and when, Copy, Send to chat and Regenerate, then its sections.
    fn summary_shown(&mut self, made: &Made, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let made_at = DateTime::from_timestamp_millis(made.made_at).map(|at| {
            let at = at.with_timezone(&Local);
            let format = format!("{}, {}", tr("%b %-d"), clock::cycle(cx).time_of_day());
            at.format(&dates::localize(&format, &at)).to_string()
        });
        let about = match made_at {
            Some(at) => trf("Made with {0} · {1}", &[&made.made_with(), &at]),
            None => trf("Made with {0}", &[&made.made_with()]),
        };
        let mut actions = vec![selected_by(
            "recap-summary-copy",
            icon_button("recap-summary-copy", Glyph::COPY, "Copy summary")
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.copy_summary(cx))),
        )];
        if !self.core.read_only() {
            actions.push(selected_by(
                "recap-summary-send",
                icon_button("recap-summary-send", Glyph::SEND, "Send summary to chat")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.preview_summary(cx))),
            ));
        }
        actions.push(selected_by(
            "recap-summary-regenerate",
            icon_button("recap-summary-regenerate", Glyph::REFRESH, "Regenerate summary")
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.summarize(cx))),
        ));
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_1()
            .child(
                div()
                    .text_color(rgb(palette.brand))
                    .child(Glyph::SPARKLES.icon().size(px(14.0))),
            )
            .child(
                div()
                    .debug_selector(|| "recap-summary-made".to_owned())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(palette.muted_foreground))
                    .child(about),
            )
            .children(actions);
        let (body, point_rows) = sections(&made.summary, made.sections, &self.keys, palette, cx);
        self.point_rows = point_rows;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("recap-summary")
                    .debug_selector(|| "recap-summary".to_owned())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.summary_scroll)
                    .px_4()
                    .pb_4()
                    .children(body),
            )
            .into_any_element()
    }

    /// The preview over the recap before the summary goes to the chat: the message as the chat will show it, Cancel
    /// and Send.
    pub(super) fn send_preview(&mut self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sending = self.sending.clone()?;
        let rich = self.summary_message(cx)?;
        let rendered = Arc::new(rich_text::layout(&rich, &Mentions::default()));
        let message = rich_text::render(&SharedString::from("recap-summary-preview-message"), &rendered, palette);
        let busy = matches!(sending, Post::Sending);
        let problem = match &sending {
            Post::Failed(why) => Some(
                div()
                    .debug_selector(|| "recap-summary-send-failed".to_owned())
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(rgb(crate::theme::DANGER))
                    .child(Glyph::CIRCLE_ALERT.icon().size(px(14.0)))
                    .child(why.clone()),
            ),
            Post::Preview | Post::Sending => None,
        };
        let dialog = preview_dialog(message, problem, busy, palette, cx);
        Some(
            div()
                .id("recap-summary-scrim")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .bg(rgb(palette.background).opacity(0.7))
                .occlude()
                .child(dialog)
                .into_any_element(),
        )
    }
}

/// The preview's box: what sending does, the message as the chat will show it, why it wasn't sent, Cancel and Send.
fn preview_dialog(
    message: AnyElement,
    problem: Option<gpui::Div>,
    busy: bool,
    palette: Palette,
    cx: &mut Context<RecapView>,
) -> gpui::Div {
    let cancel = Button::new("recap-summary-send-cancel")
        .label(tr("Cancel"))
        .outline()
        .disabled(busy)
        .on_click(cx.listener(|this, _, _, cx| this.close_preview(cx)));
    let send = Button::new("recap-summary-send-confirm")
        .icon(Glyph::SEND.icon())
        .label(tr("Send"))
        .primary()
        .spinning(busy)
        .disabled(busy)
        .on_click(cx.listener(|this, _, _, cx| this.send_summary(cx)));
    div()
        .debug_selector(|| "recap-summary-preview".to_owned())
        .occlude()
        .w(px(600.0))
        .max_w_full()
        .max_h(gpui::relative(0.85))
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.surface))
        .shadow_lg()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr("Send the summary to the chat?")),
        )
        .child(div().text_sm().text_color(rgb(palette.muted_foreground)).child(tr(
            "Everyone in this meeting's chat will see this message. Check it before you send it.",
        )))
        .child(
            div()
                .id("recap-summary-preview-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.background))
                .text_sm()
                .child(message),
        )
        .children(problem)
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(selected_by("recap-summary-send-cancel", cancel))
                .child(selected_by("recap-summary-send-confirm", send)),
        )
}

/// A state of the pane: its icon in a tinted circle, its words, and what to do.
fn state(glyph: Glyph, words: &'static str, action: Option<AnyElement>, palette: Palette) -> AnyElement {
    div()
        .flex_1()
        .p_6()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(badge(glyph, palette))
        .child(
            div()
                .debug_selector(move || format!("recap-summary-state {words}"))
                .max_w(px(340.0))
                .text_center()
                .text_color(rgb(palette.foreground))
                .child(tr(words)),
        )
        .children(action)
        .into_any_element()
}

/// An icon large in a tinted circle.
fn badge(glyph: Glyph, palette: Palette) -> gpui::Div {
    div()
        .size(px(56.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(palette.selected))
        .text_color(rgb(palette.brand))
        .child(glyph.icon().size(px(26.0)))
}

/// What goes where, under the offer and the progress.
fn privacy_note(words: String, palette: Palette) -> AnyElement {
    div()
        .debug_selector(|| "recap-summary-privacy".to_owned())
        .max_w(px(340.0))
        .flex()
        .gap_2()
        .text_xs()
        .text_color(rgb(palette.muted_foreground))
        .child(div().flex_none().pt_0p5().child(Glyph::SHIELD.icon().size(px(12.0))))
        .child(div().flex_1().min_w_0().child(words))
        .into_any_element()
}

/// The summary being made by `backend` (as the recap says it: `label`): how far it got, for how long, and Cancel.
fn running(
    (backend, label): (Backend, &str),
    stage: &str,
    started: std::time::Instant,
    palette: Palette,
    cx: &mut Context<RecapView>,
) -> AnyElement {
    let elapsed = stamp(started.elapsed().as_secs());
    let cancel = Button::new("recap-summary-cancel")
        .label(tr("Cancel"))
        .outline()
        .on_click(cx.listener(|this, _, _, cx| this.cancel_summary(cx)));
    div()
        .debug_selector(|| "recap-summary-running".to_owned())
        .flex_1()
        .p_6()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(spinner(palette))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(stage.to_owned()))
        .child(
            div()
                .text_sm()
                .text_color(rgb(palette.muted_foreground))
                .child(format!("{label} · {elapsed}")),
        )
        .child(selected_by("recap-summary-cancel", cancel))
        .child(privacy_note(
            if backend.is_cli() {
                trf(
                    "The transcript is with {0} on this computer, which sends it to {1}.",
                    &[&backend.tool(), &backend.provider()],
                )
            } else {
                trf("The transcript is with {0}.", &[&backend.tool()])
            },
            palette,
        ))
        .into_any_element()
}

/// The summary that couldn't be made: why, Try again and Dismiss.
fn failed(failure: &Failure, palette: Palette, cx: &mut Context<RecapView>) -> AnyElement {
    // a tool missing is looked for again; any other failure tries the same tool again
    let missing = matches!(failure, Failure::NotInstalled(_));
    let again = Button::new("recap-summary-retry")
        .label(tr("Try again"))
        .primary()
        .on_click(cx.listener(move |this, _, _, cx| {
            if missing {
                this.find_tools_and_summarize(cx);
            } else {
                this.summarize(cx);
            }
        }));
    let dismiss = Button::new("recap-summary-dismiss")
        .label(tr("Dismiss"))
        .outline()
        .on_click(cx.listener(|this, _, _, cx| this.cancel_summary(cx)));
    let actions = div()
        .flex()
        .gap_2()
        .child(selected_by("recap-summary-retry", again))
        .child(selected_by("recap-summary-dismiss", dismiss));
    let why = div()
        .debug_selector(|| "recap-summary-failure".to_owned())
        .max_w(px(340.0))
        .text_center()
        .text_sm()
        .text_color(rgb(palette.muted_foreground))
        .child(failure.message());
    let below = div()
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .child(why)
        .child(actions)
        .into_any_element();
    state(Glyph::CIRCLE_ALERT, SUMMARY_FAILED, Some(below), palette)
}

/// The summary's sections, as Fathom lays them out.
/// Also each point with a moment's row, by the moment's index.
fn sections(
    summary: &recap_summary::Summary,
    count: usize,
    keys: &keyboard::Handles,
    palette: Palette,
    cx: &mut Context<RecapView>,
) -> (Vec<AnyElement>, Vec<usize>) {
    let mut body = Body {
        rows: vec![event_row(
            "recap-summary-notice",
            Glyph::INFO,
            tr(recap_summary::AI_NOTICE).to_owned(),
            palette,
        )],
        moments: Vec::new(),
        keys,
        palette,
    };
    if !summary.purpose.is_empty() {
        body.rows.push(heading("Meeting purpose", "purpose"));
        body.rows
            .push(div().text_sm().child(summary.purpose.clone()).into_any_element());
    }
    if !summary.takeaways.is_empty() {
        body.rows.push(heading("Key takeaways", "takeaways"));
        for takeaway in &summary.takeaways {
            body.rows.push(dot(takeaway.clone(), palette));
        }
    }
    if !summary.topics.is_empty() {
        body.rows.push(heading("Topics", "topics"));
        for Topic { title, points } in &summary.topics {
            body.rows.push(
                div()
                    .pt_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone())
                    .into_any_element(),
            );
            for Point { text, at } in points {
                body.bullet(*at, None, text, cx);
            }
        }
    }
    if !summary.next_steps.is_empty() {
        body.rows.push(heading("Next steps", "next-steps"));
        for Step { owner, text, at } in &summary.next_steps {
            body.bullet(*at, owner.as_deref(), text, cx);
        }
    }
    if !summary.questions.is_empty() {
        body.rows.push(heading("Questions raised", "questions"));
        for Point { text, at } in &summary.questions {
            body.bullet(*at, None, text, cx);
        }
    }
    if count > 1 {
        body.rows.push(
            div()
                .debug_selector(|| "recap-summary-sections".to_owned())
                .pt_4()
                .text_xs()
                .text_color(rgb(palette.muted_foreground))
                .child(plural(
                    u64::try_from(count).unwrap_or(u64::MAX),
                    "The transcript was too long to read at once: it was read in {0} part, then summarized.",
                    "The transcript was too long to read at once: it was read in {0} parts, then summarized.",
                ))
                .into_any_element(),
        );
    }
    (body.rows, body.moments)
}

/// The summary's rows as they are made, and each point with a moment's row, by the moment's index.
struct Body<'a> {
    rows: Vec<AnyElement>,
    moments: Vec<usize>,
    keys: &'a keyboard::Handles,
    palette: Palette,
}

/// A section's heading.
fn heading(words: &'static str, key: &'static str) -> AnyElement {
    div()
        .debug_selector(move || format!("recap-summary-{key}"))
        .pt_4()
        .pb_1()
        .font_weight(FontWeight::SEMIBOLD)
        .child(tr(words))
        .into_any_element()
}

/// A takeaway: a bullet, then its words.
fn dot(words: String, palette: Palette) -> AnyElement {
    row(div().child(words), palette).into_any_element()
}

/// A bulleted row: the bullet, then `words` in the rest of the width.
fn row(words: gpui::Div, palette: Palette) -> gpui::Div {
    div()
        .pt_1()
        .flex()
        .items_start()
        .gap_2()
        .text_sm()
        .child(
            div()
                .flex_none()
                .w(px(12.0))
                .text_color(rgb(palette.muted_foreground))
                .child("•"),
        )
        .child(words.flex_1().min_w_0())
}

/// The narrowest text that still sits beside its owner.
const TEXT_BESIDE_OWNER: f32 = 160.0;

/// A point's words: its owner, if any, as wide as it is drawn, then its text in the rest of the line; `moment` names
/// them for tests.
fn words(owner: Option<&str>, text: &str, moment: Option<usize>) -> gpui::Div {
    let mut text = div().min_w_0().child(text.to_owned());
    let mut owner = owner.map(|owner| {
        div()
            .flex_none()
            .max_w_full()
            .font_weight(FontWeight::SEMIBOLD)
            .child(format!("{owner}:"))
    });
    if owner.is_some() {
        // The basis, not the text's length, decides if the text fits beside the owner; alone on a line it can shrink.
        text = text.flex_1().flex_basis(px(TEXT_BESIDE_OWNER));
    }
    let mut words = div().flex().flex_wrap().gap_x_1();
    if let Some(index) = moment {
        text = text.debug_selector(move || format!("recap-summary-at-{index}-text"));
        owner = owner.map(|owner| owner.debug_selector(move || format!("recap-summary-at-{index}-owner")));
        words = words.debug_selector(move || format!("recap-summary-at-{index}-words"));
    }
    words.children(owner).child(text)
}

impl Body<'_> {
    /// A point: a bullet, then its words; a point with a moment plays the recording from there when clicked, and the
    /// keyboard reaches it.
    fn bullet(&mut self, at: Option<u64>, owner: Option<&str>, text: &str, cx: &mut Context<RecapView>) {
        let palette = self.palette;
        let Some(at) = at else {
            self.rows
                .push(row(words(owner, text, None), palette).into_any_element());
            return;
        };
        let index = self.moments.len();
        self.moments.push(self.rows.len());
        let words = words(owner, text, Some(index));
        let key = point_key(index);
        let point = row(words, palette)
            .id(SharedString::from(key.clone()))
            .debug_selector(move || format!("recap-summary-at-{index}"))
            .rounded_sm()
            .cursor_pointer()
            .hover(move |row| row.bg(rgb(palette.hover)))
            .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(tr(PLAY_FROM_HERE)).build(window, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.seek_summary(at, window, cx)));
        let point = keyboard::stop(SharedString::from(key.clone()), point, palette).handle(&self.keys.get(&key, cx));
        self.rows.push(point.into_any_element());
    }
}

/// The key of the point with the moment at `index`.
fn point_key(index: usize) -> String {
    format!("recap-summary-at-{index}")
}

/// The id of `pane`'s pill.
fn pill_key(pane: Pane) -> &'static str {
    match pane {
        Pane::AiSummary => "recap-pane-summary",
        Pane::Transcript => "recap-pane-transcript",
    }
}
