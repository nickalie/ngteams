//! "Get email address", as browser Teams has it: opening it reads the channel's address, and a channel without one
//! (the read's `404` `NotFound`) gets one at once, members-only, so the dialog never offers a separate create step.
//! Remove asks first and only its confirming button sends the delete. Save and Remove close the dialog when the
//! service confirms; nothing is resent.
use super::*;
use crate::channel_dialog;
use crate::keyboard;
use gpui::AnyElement;
use teams_proto::{ChannelEmail, EmailSenders};

pub(super) const DOMAINS_PLACEHOLDER: &str = "e.g. microsoft.com, gmail.com";
const INVALID_DOMAINS: &str = "Please enter a valid domain(s).";
const REMOVE_QUESTION: &str = "Are you sure you want to remove this channel's email address?";

/// Where the dialog is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Step {
    #[default]
    Reading,
    /// The channel had no address; Teams gives it one as the dialog opens.
    Creating,
    Shown,
    /// "Remove email address" asks first.
    Confirm,
    /// No address, and this account can't give it one here.
    Missing,
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Load,
    Forbidden,
}
impl Failure {
    fn key(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Forbidden => "forbidden",
        }
    }
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Load => (
                "We couldn\u{2019}t get the email address of this channel.",
                "Make sure you're connected to the internet and try getting the email address for the channel again.",
            ),
            Self::Forbidden => (
                "Sorry, you do not have access.",
                "Please contact your admin or IT for access to the channel email.",
            ),
        }
    }
    fn of(error: &EngineError) -> Self {
        match error {
            EngineError::TeamNotChanged { code: Some(code) }
                if code.contains("Permission") || code.contains("Forbidden") =>
            {
                Self::Forbidden
            }
            _ => Self::Load,
        }
    }
}

/// The sender choices in Teams' order: the wire key and the words.
const SENDERS: [(&str, &str); 3] = [
    ("anyone", "Anyone can send emails to this address"),
    ("members", "Only members of this team"),
    ("domains", "Only email sent from these domains:"),
];

#[derive(Default)]
pub(super) struct Email {
    pub step: Step,
    pub address: Option<ChannelEmail>,
    /// The chosen sender type's wire key.
    pub senders: String,
    pub advanced: bool,
    /// Set once the dialog creates: a later empty read, Try again too, fails; only Teams' coded refusal clears it.
    pub created: bool,
    pub problem: Option<&'static str>,
    /// The sender choices' focus: one radio group, the chosen choice its tab stop.
    pub choices: keyboard::Handles,
}

impl ChannelManagement {
    /// Opens the advanced settings with the sender type `senders` (its wire key) chosen and `domains` typed, as a
    /// person does.
    pub fn show_email_settings(&mut self, senders: &str, domains: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.email.advanced = true;
        senders.clone_into(&mut self.email.senders);
        self.domains
            .update(cx, |state, cx| state.set_value(domains.to_owned(), window, cx));
        cx.notify();
    }

    /// Asks before removing the address, as "Remove email address" does.
    pub fn ask_remove_email(&mut self, cx: &mut Context<Self>) {
        if self.email.step == Step::Shown {
            self.email.step = Step::Confirm;
            cx.notify();
        }
    }

    pub(super) fn email_loaded(&mut self, data: &ChannelData, window: &mut Window, cx: &mut Context<Self>) {
        let Some(email) = ChannelEmail::read(&data.0) else {
            if self.email.created {
                self.email.step = Step::Failed(Failure::Load);
            } else if self.core.read_only() || self.channel.kind != ChannelKind::Standard {
                self.email.step = Step::Missing;
            } else {
                self.create_email(window, cx);
            }
            return;
        };
        let domains = match &email.senders {
            EmailSenders::Domains(domains) => domains.join(", "),
            _ => String::new(),
        };
        self.domains
            .update(cx, |state, cx| state.set_value(domains, window, cx));
        email.senders.key().clone_into(&mut self.email.senders);
        self.email.address = Some(email);
        self.email.step = Step::Shown;
    }

    pub(super) fn email_failed(&mut self, error: &EngineError) {
        self.email.step = Step::Failed(Failure::of(error));
    }

    fn create_failed(&mut self, error: &EngineError) {
        // Without Teams' code the create may have landed, and a second one would be a blind resend.
        if matches!(error, EngineError::TeamNotChanged { code: Some(_) }) {
            self.email.created = false;
        }
        self.email_failed(error);
    }

    fn create_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.email.step = Step::Creating;
        self.email.created = true;
        let reply = self.core.team_write(
            TeamWrite::Channel(ChannelWrite {
                target: self.target(),
                action: ChannelChange::CreateEmail,
            }),
            None,
        );
        let window = window.window_handle();
        self.working = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = reply.await;
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.working = None;
                    match result {
                        Ok(_) => this.reload(window, cx),
                        Err(error) => this.create_failed(&error),
                    }
                    cx.notify();
                })
            });
        }));
    }

    /// The sender choice Save sends, or why it can't be sent yet.
    pub(super) fn email_senders(&self, cx: &App) -> Result<EmailSenders, Option<&'static str>> {
        let mut domains = Vec::new();
        if self.email.senders == "domains" {
            domains = self.domain_list(cx);
            if domains.is_empty() {
                return Err(None);
            }
            if !domains.iter().all(|domain| valid_domain(domain)) {
                return Err(Some(INVALID_DOMAINS));
            }
        }
        Ok(EmailSenders::of(&self.email.senders, domains))
    }

    fn save_email(&mut self, cx: &mut Context<Self>) {
        if let Ok(senders) = self.email_senders(cx) {
            self.email_write(ChannelChange::UpdateEmail(senders), cx);
        }
    }

    fn email_write(&mut self, action: ChannelChange, cx: &mut Context<Self>) {
        if self.core.read_only() || self.working.is_some() {
            return;
        }
        self.email.problem = None;
        let reply = self.core.team_write(
            TeamWrite::Channel(ChannelWrite {
                target: self.target(),
                action,
            }),
            None,
        );
        self.working = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.working = None;
                match result {
                    Ok(_) => cx.emit(TeamDialogEvent::Closed),
                    Err(error) => {
                        this.email.step = Step::Shown;
                        this.email.problem = Some(match Failure::of(&error) {
                            Failure::Forbidden => "Sorry, you do not have access.",
                            Failure::Load => "Please try again later.",
                        });
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The address as Teams shows and copies it: `<channel> - <team> <address>`.
    fn email_line(&self) -> Option<String> {
        let email = self.email.address.as_ref()?;
        Some(format!(
            "{} - {} <{}>",
            self.channel.name, self.team.name, email.address
        ))
    }

    fn copy_email(&self, cx: &mut Context<Self>) {
        if let Some(line) = self.email_line() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(line));
            cx.emit(TeamDialogEvent::Closed);
        }
    }

    fn email_manages(&self) -> bool {
        !self.core.read_only() && channel_menu::can_manage(&self.team, &self.channel)
    }

    pub(super) fn email_escape(&mut self, cx: &mut Context<Self>) {
        if self.email.step == Step::Confirm {
            self.email.step = Step::Shown;
            cx.notify();
        } else {
            self.close(cx);
        }
    }

    /// The dialog's parts for its step: a title, the body and the buttons.
    pub(super) fn email_parts(&self, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.email.step {
            Step::Reading | Step::Creating => vec![
                team_dialogs::title(Mode::Email.title()).into_any_element(),
                div()
                    .debug_selector(|| "channel-email-loading".to_owned())
                    .h(px(96.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(gpui_component::spinner::Spinner::new())
                    .into_any_element(),
                self.email_buttons(None, cx),
            ],
            Step::Confirm => vec![
                div()
                    .debug_selector(|| "channel-email-confirm".to_owned())
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(REMOVE_QUESTION)
                    .into_any_element(),
                self.confirm_buttons(cx),
            ],
            Step::Missing => vec![
                team_dialogs::title(Mode::Email.title()).into_any_element(),
                div()
                    .debug_selector(|| "channel-email-missing".to_owned())
                    .child("This channel doesn't have an email address yet.")
                    .into_any_element(),
                self.email_buttons(None, cx),
            ],
            Step::Failed(failure) => {
                let (headline, words) = failure.words();
                vec![
                    team_dialogs::title(Mode::Email.title()).into_any_element(),
                    div()
                        .debug_selector(|| "channel-email-failed".to_owned())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .debug_selector(move || format!("channel-email-failed-{}", failure.key()))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(headline),
                        )
                        .child(div().text_sm().text_color(rgb(palette.muted_foreground)).child(words))
                        .into_any_element(),
                    Self::failed_buttons(cx),
                ]
            }
            Step::Shown => self.shown_parts(palette, cx),
        }
    }

    fn shown_parts(&self, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts = vec![
            team_dialogs::title(Mode::Email.title()).into_any_element(),
            self.address_box(palette),
        ];
        if self.email_manages() {
            parts.push(self.email_action(
                "channel-email-remove",
                Glyph::TRASH,
                "Remove email address",
                cx.listener(|this, _, _, cx| {
                    this.email.step = Step::Confirm;
                    cx.notify();
                }),
            ));
            let chevron = if self.email.advanced {
                Glyph::CHEVRON_DOWN
            } else {
                Glyph::CHEVRON_RIGHT
            };
            parts.push(self.email_action(
                "channel-email-settings",
                chevron,
                "Advanced settings",
                cx.listener(|this, _, _, cx| {
                    this.email.advanced = !this.email.advanced;
                    cx.notify();
                }),
            ));
            if self.email.advanced {
                parts.push(self.sender_choices(palette, cx));
            }
        }
        if let Some(problem) = self.email.problem {
            parts.push(team_dialogs::problem("channel-management-error", problem).into_any_element());
        }
        let save = self.email.advanced && self.email_manages();
        parts.push(self.email_buttons(Some(save), cx));
        parts
    }

    /// The address in a box, drawn selected as Teams opens it.
    fn address_box(&self, palette: Palette) -> AnyElement {
        div()
            .debug_selector(|| "channel-email-address".to_owned())
            .min_h(px(32.0))
            .px_3()
            .py_1()
            .flex()
            .items_center()
            .rounded_t_md()
            .bg(rgb(palette.hover))
            .border_b_2()
            .border_color(rgb(palette.brand))
            .child(
                div()
                    .debug_selector(|| "channel-email-line".to_owned())
                    .min_w_0()
                    .px_0p5()
                    .bg(rgb(selected_line(palette).fill))
                    .text_color(rgb(selected_line(palette).text))
                    .child(self.email_line().unwrap_or_default()),
            )
            .into_any_element()
    }

    fn email_action(
        &self,
        selector: &'static str,
        glyph: Glyph,
        words: &'static str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        div()
            .flex()
            .child(selected_by(
                selector,
                Button::new(selector)
                    .ghost()
                    .icon(glyph.icon().size(px(16.0)))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(words))
                    .disabled(self.working.is_some())
                    .on_click(on_click),
            ))
            .into_any_element()
    }

    /// A sender choice as Teams draws it: a ring with a dot when chosen, then the words. The choices are one radio
    /// group: Tab stops on the chosen one, the arrows choose another.
    fn sender_choice(
        &self,
        key: &'static str,
        words: &'static str,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.email.senders == key;
        let enabled = self.working.is_none();
        let known = SENDERS.iter().any(|(shown, _)| *shown == self.email.senders);
        // An uncaptured sender type chooses no row; the first then keeps the group's tab stop.
        let tab_stop = enabled && (chosen || (!known && key == SENDERS[0].0));
        let id = format!("channel-email-allowed-{key}");
        let row = div()
            .debug_selector(|| id.clone())
            .id(SharedString::from(id.clone()))
            .flex()
            .items_center()
            .gap_2()
            .rounded_sm()
            .child(
                channel_dialog::radio(chosen, palette)
                    .when(chosen, |mark| mark.debug_selector(move || format!("{id}-dot"))),
            )
            .child(
                div()
                    .text_color(rgb(if chosen && enabled {
                        palette.foreground
                    } else {
                        palette.muted_foreground
                    }))
                    .child(words),
            )
            .when(enabled, |row| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_senders(key, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        this.sender_key(key, event, window, cx);
                    }))
            });
        div()
            .flex()
            .child(
                keyboard::stop(SharedString::from(format!("channel-email-allowed-{key}")), row, palette)
                    .handle(&self.email.choices.get(key, cx))
                    .tab_stop(tab_stop),
            )
            .into_any_element()
    }

    fn choose_senders(&mut self, key: &'static str, cx: &mut Context<Self>) {
        key.clone_into(&mut self.email.senders);
        cx.notify();
    }

    /// The sender choices' keys, as a radio group's: the arrows choose the other choice, the keyboard on it.
    fn sender_key(&mut self, key: &'static str, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = SENDERS.iter().position(|(shown, _)| *shown == key).unwrap_or(0);
        let Some(to) = keyboard::step(event, SENDERS.len(), at) else {
            return;
        };
        cx.stop_propagation();
        let (key, _) = SENDERS[to];
        self.choose_senders(key, cx);
        self.email.choices.get(key, cx).focus(window, cx);
    }

    fn sender_choices(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut choices = div().flex().flex_col().gap_2().pl_8();
        for (key, words) in SENDERS {
            choices = choices.child(self.sender_choice(key, words, palette, cx));
        }
        let domains = self.email.senders == "domains";
        let problem = if domains {
            self.email_senders(cx).err().flatten()
        } else {
            None
        };
        choices
            .child(div().pl_6().child(selected_by(
                "channel-email-domains",
                Input::new(&self.domains).disabled(!domains || self.working.is_some()),
            )))
            .children(problem.map(|words| {
                div()
                    .pl_6()
                    .child(team_dialogs::problem("channel-management-validation", words))
            }))
            .into_any_element()
    }

    /// Close, then Copy, or Save while the advanced settings are open.
    fn email_buttons(&self, save: Option<bool>, cx: &mut Context<Self>) -> AnyElement {
        let close = selected_by(
            "channel-management-cancel",
            Button::new("channel-management-cancel")
                .outline()
                .label("Close")
                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
        );
        let primary = save.map(|save| {
            let (id, words, enabled) = if save {
                let ready = self.email_senders(cx).is_ok();
                ("channel-management-save", "Save", ready)
            } else {
                ("channel-email-copy", "Copy", true)
            };
            selected_by(
                id,
                Button::new(id)
                    .primary()
                    .label(words)
                    .spinning(self.working.is_some())
                    .disabled(!enabled || self.working.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if save {
                            this.save_email(cx);
                        } else {
                            this.copy_email(cx);
                        }
                    })),
            )
        });
        team_dialogs::buttons()
            .child(close)
            .children(primary)
            .into_any_element()
    }

    fn confirm_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        team_dialogs::buttons()
            .child(selected_by(
                "channel-email-remove-back",
                Button::new("channel-email-remove-back")
                    .outline()
                    .label("Back")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.email.step = Step::Shown;
                        cx.notify();
                    })),
            ))
            .child(selected_by(
                "channel-email-remove-confirm",
                Button::new("channel-email-remove-confirm")
                    .primary()
                    .label("Remove")
                    .spinning(self.working.is_some())
                    .disabled(self.working.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.email_write(ChannelChange::RemoveEmail, cx))),
            ))
            .into_any_element()
    }

    fn failed_buttons(cx: &mut Context<Self>) -> AnyElement {
        team_dialogs::buttons()
            .child(selected_by(
                "channel-management-reload",
                Button::new("channel-management-reload")
                    .outline()
                    .label("Try again")
                    .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
            ))
            .child(selected_by(
                "channel-management-cancel",
                Button::new("channel-management-cancel")
                    .primary()
                    .label("OK")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            ))
            .into_any_element()
    }
}

/// The colours of selected text: the theme's selection, as Teams draws the address it opens selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SelectedLine {
    fill: u32,
    text: u32,
}

fn selected_line(palette: Palette) -> SelectedLine {
    SelectedLine {
        fill: palette.selection,
        text: palette.foreground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(colour: u32) -> f32 {
        let channel = |shift: u32| {
            let value = f32::from(u8::try_from((colour >> shift) & 0xff).unwrap_or(0)) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(one: u32, two: u32) -> f32 {
        let (light, dark) = (luminance(one).max(luminance(two)), luminance(one).min(luminance(two)));
        (light + 0.05) / (dark + 0.05)
    }

    /// Teams Dark selects the address white on dark blue; the brand fill drew it dark on light purple.
    #[test]
    fn the_address_line_takes_each_themes_selection_colours() {
        let dark = selected_line(teams_theme::DARK_PALETTE);
        assert_eq!(dark.text, 0x00ff_ffff, "white text in Teams Dark");
        assert!(
            luminance(dark.fill) < 0.2,
            "a dark fill in Teams Dark: {:06x}",
            dark.fill
        );
        for spec in teams_theme::THEMES {
            let line = selected_line(spec.palette);
            assert_eq!(line.fill, spec.palette.selection, "{}", spec.name);
            assert_eq!(line.text, spec.palette.foreground, "{}", spec.name);
        }
        for palette in [
            teams_theme::LIGHT_PALETTE,
            teams_theme::DARK_PALETTE,
            teams_theme::HIGH_CONTRAST_PALETTE,
        ] {
            let line = selected_line(palette);
            assert!(contrast(line.fill, line.text) >= 4.5, "{line:?} reads");
        }
    }
}
