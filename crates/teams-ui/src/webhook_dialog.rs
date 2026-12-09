//! Manage team's outgoing webhook dialog (`docs/protocol/bots.md`, "Outgoing webhooks"), as browser Teams draws it:
//!
//! - **Create an outgoing webhook**: the intro with "Click to learn more", then Name, Callback URL and Description (all
//!   required) and "Profile picture (optional) - 30kb max, png only" with Choose File. A valid field shows a green
//!   check; a URL that is not HTTPS says "Not a valid URL"; an empty field that was touched says "Required". Create
//!   goes only when all three are filled. Teams then shows the security token once, with "Copy to clipboard"; Close
//!   tells the page to read the list again.
//! - **Edit an outgoing webhook**: the same form on a webhook; Save sends the whole form again.
//!
//! Any failure says "Error submitting webhook!" and keeps the fields. A picture that is not a PNG of at most 30 KB is
//! refused when it is chosen. Nothing is sent but through [`Core::team_write`], and only on Create or Save.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, AsyncApp, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathPromptOptions, Render, SharedString,
    Styled as _, Subscription, Task, WeakEntity, Window, div, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::{Disableable as _, FocusTrapElement as _, Sizable as _};
use teams_core::EngineError;
use teams_proto::{
    OutgoingWebhook, SecurityToken, TeamWrite, WEBHOOK_PICTURE_LIMIT, WebhookForm, WebhookPicture, webhook_picture_fits,
};
use teams_store::Team;

use crate::bridge::Core;
use crate::icons::{Glyph, Spinning as _, selected_by};
use crate::l10n::tr;
use crate::team_app_dialogs::picture_format;
use crate::team_dialogs::{TeamDialogEvent, buttons, selected_by_full, surface, title};
use crate::theme::{self, Palette};

/// What Teams' dialog says before its fields; its last words are the link.
pub const INTRO: &str = "Outgoing webhooks allow you to send commands to services that respond with messages and rich \
                         cards. While you control whether data is sent to or received from third parties, Microsoft \
                         recommends that you only integrate with trusted systems. ";

/// The intro's link words and what follows them.
const LEARN_MORE: (&str, &str) = ("Click to learn more", "{0} about outgoing webhooks.");

/// Where "Click to learn more" leads: Microsoft's page on outgoing webhooks.
pub const LEARN_MORE_URL: &str =
    "https://learn.microsoft.com/microsoftteams/platform/webhooks-and-connectors/how-to/add-outgoing-webhook";

/// What any failed Create or Save says, as Teams says it.
pub const SUBMIT_FAILED: &str = "Error submitting webhook!";

/// What a callback URL that is not HTTPS gets.
pub const NOT_A_VALID_URL: &str = "Not a valid URL";

/// What an empty required field that was touched gets.
pub const REQUIRED: &str = "Required";

/// What a picture that is not a PNG gets.
pub const PICTURE_NOT_PNG: &str = "Choose a PNG picture";

/// What a picture over [`WEBHOOK_PICTURE_LIMIT`] gets.
pub const PICTURE_TOO_BIG: &str = "Choose a picture of 30 KB or less";

/// What a picture that cannot be read gets.
pub const PICTURE_UNREADABLE: &str = "That file can't be read";

/// The token step's first line.
pub const TOKEN_TITLE: &str = "Congratulations! Your new webhook is nearly ready.";

/// What the token step says about the token.
pub const TOKEN_WORDS: &str = "Use this token to securely communicate with Microsoft Teams. Save this in a secure \
                               location as it will not be shown again.";

/// Whether `url` is a callback URL Teams takes: `https://` and a host.
#[must_use]
pub fn valid_callback_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| url.scheme() == "https" && url.host_str().is_some_and(|host| !host.is_empty()))
}

/// The dialog's form, or its token once a create was answered, and whether it was copied.
enum Step {
    Form,
    Token { token: SecurityToken, copied: bool },
}

/// Which fields were typed in, so an empty one says "Required" only after that.
#[derive(Clone, Copy, Default)]
struct Touched {
    name: bool,
    url: bool,
    description: bool,
}

/// A field's state as its mark and its words show it.
enum Check {
    Unknown,
    Valid,
    Problem(&'static str),
}

/// The outgoing webhook dialog (see the module docs).
pub struct WebhookDialog {
    core: Arc<dyn Core>,
    team: Team,
    /// The webhook it edits; none when it creates one.
    editing: Option<OutgoingWebhook>,
    name: Entity<InputState>,
    url: Entity<InputState>,
    description: Entity<TextareaState>,
    touched: Touched,
    picture: WebhookPicture,
    /// The chosen file's name, while one is chosen.
    file_name: Option<String>,
    picture_problem: Option<&'static str>,
    /// The picture the edited webhook has, once read.
    current: Option<Vec<u8>>,
    step: Step,
    saving: bool,
    /// A picture's file picker or read is under way.
    uploading: bool,
    failed: bool,
    _reading: Option<Task<()>>,
    upload: Option<Task<()>>,
    working: Option<Task<()>>,
    focus: FocusHandle,
    _typed: Vec<Subscription>,
}

impl EventEmitter<TeamDialogEvent> for WebhookDialog {}

impl WebhookDialog {
    /// "Create an outgoing webhook" on `team`, or the Edit of `editing`, its fields filled in.
    pub fn new(
        core: Arc<dyn Core>,
        team: Team,
        editing: Option<OutgoingWebhook>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hook = editing.as_ref();
        let field = |value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let name = field(hook.map(|hook| hook.name.clone()).unwrap_or_default(), window, cx);
        let url = field(
            hook.and_then(|hook| hook.callback_url.clone()).unwrap_or_default(),
            window,
            cx,
        );
        let described = hook.map(|hook| hook.description.clone()).unwrap_or_default();
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(described)
                .soft_wrap(true)
                .auto_grow(3, 3)
        });
        let typed = vec![
            Self::touch(cx, &name, |touched| touched.name = true),
            Self::touch(cx, &url, |touched| touched.url = true),
            cx.subscribe(&description, |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.touched.description = true;
                    this.failed = false;
                    cx.notify();
                }
            }),
        ];
        name.update(cx, |name, cx| name.focus(window, cx));
        let reading = Self::read_current(core.as_ref(), editing.as_ref(), cx);
        Self {
            core,
            team,
            editing,
            name,
            url,
            description,
            touched: Touched::default(),
            picture: WebhookPicture::Keep,
            file_name: None,
            picture_problem: None,
            current: None,
            step: Step::Form,
            saving: false,
            uploading: false,
            failed: false,
            _reading: reading,
            upload: None,
            working: None,
            focus: cx.focus_handle(),
            _typed: typed,
        }
    }

    fn touch(cx: &mut Context<Self>, input: &Entity<InputState>, mark: fn(&mut Touched)) -> Subscription {
        cx.subscribe(input, move |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                mark(&mut this.touched);
                this.failed = false;
                cx.notify();
            }
        })
    }

    fn read_current(core: &dyn Core, editing: Option<&OutgoingWebhook>, cx: &mut Context<Self>) -> Option<Task<()>> {
        let url = editing?.picture_url.clone()?;
        let reply = core.message_picture(url);
        Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let current = reply.await.ok().flatten().map(|picture| picture.bytes.clone());
            let _ = this.update(cx, |this, cx| {
                this.current = current;
                cx.notify();
            });
        }))
    }

    /// The form's fields set to these words, as typed.
    pub fn fill(&mut self, (name, url, description): (&str, &str, &str), window: &mut Window, cx: &mut Context<Self>) {
        for (input, text) in [(&self.name, name), (&self.url, url)] {
            let text = text.to_owned();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.touched = Touched {
            name: self.touched.name || !name.is_empty(),
            url: self.touched.url || !url.is_empty(),
            description: self.touched.description || !description.is_empty(),
        };
        let description = description.to_owned();
        self.description
            .update(cx, |input, cx| input.set_value(description, window, cx));
        cx.notify();
    }

    /// The name, callback URL and description as typed, trimmed.
    #[must_use]
    pub fn values(&self, cx: &Context<Self>) -> (String, String, String) {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        (
            text(&self.name),
            text(&self.url),
            self.description.read(cx).value().trim().to_owned(),
        )
    }

    /// Whether Create or Save may go: a name, an HTTPS callback URL and a description, nothing under way.
    #[must_use]
    pub fn can_send(&self, cx: &Context<Self>) -> bool {
        let (name, url, description) = self.values(cx);
        !self.saving && !self.uploading && !name.is_empty() && valid_callback_url(&url) && !description.is_empty()
    }

    /// "Error submitting webhook!" while the dialog says it.
    #[must_use]
    pub fn problem(&self) -> Option<&'static str> {
        self.failed.then_some(SUBMIT_FAILED)
    }

    /// Why the chosen picture was refused, while the dialog says it.
    #[must_use]
    pub fn picture_problem(&self) -> Option<&'static str> {
        self.picture_problem
    }

    /// What the callback URL field says: [`NOT_A_VALID_URL`], [`REQUIRED`], or nothing.
    #[must_use]
    pub fn url_problem(&self, cx: &Context<Self>) -> Option<&'static str> {
        match self.url_check(cx) {
            Check::Problem(words) => Some(words),
            Check::Unknown | Check::Valid => None,
        }
    }

    /// The token the create's answer showed, while the dialog shows it.
    #[must_use]
    pub fn token(&self) -> Option<&str> {
        match &self.step {
            Step::Token { token, .. } => Some(token.as_str()),
            Step::Form => None,
        }
    }

    fn text_check(value: &str, touched: bool) -> Check {
        if !value.is_empty() {
            Check::Valid
        } else if touched {
            Check::Problem(REQUIRED)
        } else {
            Check::Unknown
        }
    }

    fn url_check(&self, cx: &Context<Self>) -> Check {
        let (_, url, _) = self.values(cx);
        if url.is_empty() {
            Self::text_check(&url, self.touched.url)
        } else if valid_callback_url(&url) {
            Check::Valid
        } else {
            Check::Problem(NOT_A_VALID_URL)
        }
    }

    /// A picture's bytes chosen as `file_name`: taken when [`webhook_picture_fits`], else refused with why.
    pub fn choose(&mut self, bytes: Vec<u8>, file_name: Option<String>, cx: &mut Context<Self>) {
        if webhook_picture_fits(&bytes) {
            self.picture_problem = None;
            self.picture = WebhookPicture::Set(bytes);
            self.file_name = file_name;
        } else {
            self.picture_problem = Some(if bytes.len() > WEBHOOK_PICTURE_LIMIT {
                PICTURE_TOO_BIG
            } else {
                PICTURE_NOT_PNG
            });
        }
        cx.notify();
    }

    /// Choose File: a picture picked from the disk.
    pub fn upload(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Choose").into()),
            ..PathPromptOptions::default()
        });
        self.uploading = true;
        cx.notify();
        self.upload = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let path: Option<PathBuf> = picked
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|paths| paths.into_iter().next());
            let read = match path {
                Some(path) => {
                    let file_name = path.file_name().map(|name| name.to_string_lossy().into_owned());
                    let bytes = cx.background_spawn(async move { std::fs::read(path) }).await;
                    Some((bytes, file_name))
                }
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.uploading = false;
                match read {
                    Some((Ok(bytes), file_name)) => this.choose(bytes, file_name, cx),
                    Some((Err(error), _)) => {
                        log::info!("a webhook's picture couldn't be read: {error}");
                        this.picture_problem = Some(PICTURE_UNREADABLE);
                    }
                    None => {}
                }
                cx.notify();
            });
        }));
    }

    /// The form as the write sends it: all of it, each time.
    fn form(&self, cx: &Context<Self>) -> WebhookForm {
        let (name, callback_url, description) = self.values(cx);
        WebhookForm {
            name,
            callback_url,
            description,
            picture: self.picture.clone(),
        }
    }

    /// Create or Save.
    pub fn send(&mut self, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let team = self.team.id.clone();
        let form = self.form(cx);
        let write = match &self.editing {
            Some(hook) => TeamWrite::ChangeOutgoingWebhook {
                team,
                webhook: Box::new(hook.clone()),
                form,
            },
            None => TeamWrite::CreateOutgoingWebhook {
                team,
                group: self.team.group_id.clone().unwrap_or_default(),
                form,
            },
        };
        self.saving = true;
        self.failed = false;
        cx.notify();
        let reply = self.core.team_write(write, None);
        self.working = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = reply.await;
            let _ = this.update(cx, |this, cx| this.answered(answer, cx));
        }));
    }

    fn answered(&mut self, answer: Result<teams_core::TeamWritten, EngineError>, cx: &mut Context<Self>) {
        self.saving = false;
        match answer {
            Ok(written) if self.editing.is_none() => match written.created_webhook {
                Some(created) => {
                    self.step = Step::Token {
                        token: created.token,
                        copied: false,
                    };
                }
                None => self.closed_changed("Outgoing webhook created", cx),
            },
            Ok(_) => self.closed_changed("Outgoing webhook updated", cx),
            Err(_) => self.failed = true,
        }
        cx.notify();
    }

    fn closed_changed(&self, words: &'static str, cx: &mut Context<Self>) {
        cx.emit(TeamDialogEvent::Changed {
            team: self.team.id.clone(),
            words,
        });
    }

    /// The token step's "Copy to clipboard".
    pub fn copy_token(&mut self, cx: &mut Context<Self>) {
        if let Step::Token { token, copied } = &mut self.step {
            cx.write_to_clipboard(ClipboardItem::new_string(token.as_str().to_owned()));
            *copied = true;
            cx.notify();
        }
    }

    /// Close or Cancel: after a create, the page reads its list again.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        // A create's answer holds the only copy of the token, so the dialog stays until it comes.
        if self.saving {
            return;
        }
        match self.step {
            Step::Token { .. } => self.closed_changed("Outgoing webhook created", cx),
            Step::Form => cx.emit(TeamDialogEvent::Closed),
        }
    }
}

/// A field's label, muted as Teams draws it, with the red mark when it is required.
fn field_label(words: &'static str, required: bool, palette: Palette) -> gpui::Div {
    div()
        .flex()
        .gap_1()
        .text_xs()
        .text_color(rgb(palette.muted_foreground))
        .child(tr(words))
        .when(required, |label| {
            label.child(div().text_color(rgb(theme::DANGER)).child("*"))
        })
}

/// A field's words under it, red.
fn field_problem(selector: String, words: &'static str) -> gpui::Div {
    div()
        .debug_selector(move || selector.clone())
        .text_sm()
        .text_color(rgb(theme::DANGER))
        .child(tr(words))
}

/// The mark at a field's right end: a green check, or a red alert.
fn check_mark(check: &Check, selector: &'static str) -> Option<AnyElement> {
    let (glyph, colour, state) = match check {
        Check::Unknown => return None,
        Check::Valid => (Glyph::CIRCLE_CHECK, theme::SUCCESS, "valid"),
        Check::Problem(_) => (Glyph::CIRCLE_ALERT_FILLED, theme::DANGER, "invalid"),
    };
    Some(
        div()
            .debug_selector(move || format!("{selector}-{state}"))
            .flex_none()
            .text_color(rgb(colour))
            .child(glyph.icon().size(px(16.0)))
            .into_any_element(),
    )
}

/// The intro, its "Click to learn more" a link to Microsoft's page.
fn intro(palette: Palette) -> AnyElement {
    let intro = format!("{} ", tr(INTRO.trim_end()));
    let link = tr(LEARN_MORE.0);
    let (before, after) = tr(LEARN_MORE.1).split_once("{0}").unwrap_or(("", ""));
    let start = intro.len() + before.len();
    let range = start..start + link.len();
    let style = gpui::HighlightStyle {
        color: Some(rgb(palette.brand).into()),
        ..gpui::HighlightStyle::default()
    };
    div()
        .debug_selector(|| "webhook-intro".to_owned())
        .text_sm()
        .child(
            gpui::InteractiveText::new(
                "webhook-intro",
                gpui::StyledText::new(format!("{intro}{before}{link}{after}"))
                    .with_highlights([(range.clone(), style)]),
            )
            .on_click(vec![range], |_, _, cx| cx.open_url(LEARN_MORE_URL)),
        )
        .into_any_element()
}

/// A field's column: its label, its box and its words.
fn field_column() -> gpui::Div {
    div().flex().flex_col().gap_1()
}

impl WebhookDialog {
    fn line_field(
        (selector, words): (&'static str, &'static str),
        input: &Entity<InputState>,
        check: &Check,
        palette: Palette,
    ) -> gpui::Div {
        let mut field = Input::new(input).suffix(div().flex_none().children(check_mark(check, selector)));
        if matches!(check, Check::Problem(_)) {
            field = field.focus_bordered(false).border_color(rgb(theme::DANGER));
        }
        field_column()
            .child(field_label(words, true, palette))
            .child(selected_by_full(selector, field))
            .children(match check {
                Check::Problem(problem) => Some(field_problem(format!("{selector}-problem"), problem)),
                Check::Unknown | Check::Valid => None,
            })
    }

    fn description_field(&self, palette: Palette, cx: &Context<Self>) -> gpui::Div {
        let (_, _, description) = self.values(cx);
        let check = Self::text_check(&description, self.touched.description);
        let mut field = Textarea::new(&self.description).h(px(80.0));
        if matches!(check, Check::Problem(_)) {
            field = field.border_color(rgb(theme::DANGER));
        }
        field_column()
            .child(field_label("Description", true, palette))
            .child(selected_by_full("webhook-description", field))
            .children(match check {
                Check::Problem(problem) => Some(field_problem("webhook-description-problem".to_owned(), problem)),
                Check::Unknown | Check::Valid => None,
            })
    }

    fn shown_picture(&self) -> Option<&Vec<u8>> {
        match &self.picture {
            WebhookPicture::Set(bytes) => Some(bytes),
            WebhookPicture::Keep => self.current.as_ref(),
        }
    }

    fn preview(&self) -> Option<AnyElement> {
        let bytes = self.shown_picture()?;
        let format = picture_format(bytes)?;
        Some(
            div()
                .debug_selector(|| "webhook-picture".to_owned())
                .size(px(48.0))
                .flex_none()
                .overflow_hidden()
                .child(gpui::img(Arc::new(Image::from_bytes(format, bytes.clone()))).size_full())
                .into_any_element(),
        )
    }

    fn picture_field(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let chosen: SharedString = match (&self.file_name, &self.picture) {
            (Some(name), WebhookPicture::Set(_)) => name.clone().into(),
            _ => tr("No file chosen").into(),
        };
        let chooser = div()
            .flex()
            .items_center()
            .gap_3()
            .children(self.preview())
            .child(selected_by(
                "webhook-upload",
                Button::new("webhook-upload")
                    .outline()
                    .small()
                    .label(tr("Choose File"))
                    .disabled(self.saving || self.uploading)
                    .on_click(cx.listener(|this, _, _, cx| this.upload(cx))),
            ))
            .child(
                div()
                    .debug_selector(|| "webhook-file-name".to_owned())
                    .text_sm()
                    .truncate()
                    .child(chosen),
            );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(field_label(
                "Profile picture (optional) - 30kb max, png only",
                false,
                palette,
            ))
            .child(chooser)
            .children(
                self.picture_problem
                    .map(|words| field_problem("webhook-picture-problem".to_owned(), words)),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (send, sending) = if self.editing.is_some() {
            ("Save", "Saving...")
        } else {
            ("Create", "Creating...")
        };
        buttons()
            .child(selected_by(
                "webhook-cancel",
                Button::new("webhook-cancel")
                    .outline()
                    .label(tr("Cancel"))
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            ))
            .child(selected_by(
                "webhook-send",
                Button::new("webhook-send")
                    .primary()
                    .label(tr(if self.saving { sending } else { send }))
                    .spinning(self.saving)
                    .disabled(!self.can_send(cx))
                    .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
            ))
    }

    fn form_step(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let (name, _, _) = self.values(cx);
        let name_check = Self::text_check(&name, self.touched.name);
        let url_check = self.url_check(cx);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(title(tr(if self.editing.is_some() {
                "Edit an outgoing webhook"
            } else {
                "Create an outgoing webhook"
            })))
            .child(intro(palette))
            .child(div().h(px(4.0)))
            .child(Self::line_field(
                ("webhook-name", "Name"),
                &self.name,
                &name_check,
                palette,
            ))
            .child(Self::line_field(
                ("webhook-url", "Callback URL"),
                &self.url,
                &url_check,
                palette,
            ))
            .child(self.description_field(palette, cx))
            .child(self.picture_field(palette, cx))
            .children(self.problem().map(|words| {
                div()
                    .debug_selector(|| "webhook-problem".to_owned())
                    .text_sm()
                    .text_color(rgb(theme::DANGER))
                    .child(tr(words))
            }))
            .child(self.footer(cx))
    }

    fn token_step((token, copied): (&str, bool), palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(title(tr("Create an outgoing webhook")))
            .child(
                div()
                    .debug_selector(|| "webhook-token-title".to_owned())
                    .child(tr(TOKEN_TITLE)),
            )
            .child(field_label("Security token", false, palette))
            .child(
                div()
                    .debug_selector(|| "webhook-token".to_owned())
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(rgb(palette.background))
                    .font_family("monospace")
                    .text_sm()
                    .truncate()
                    .child(token.to_owned()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(palette.muted_foreground))
                    .child(tr(TOKEN_WORDS)),
            )
            .child(
                div().flex().child(selected_by(
                    "webhook-token-copy",
                    Button::new("webhook-token-copy")
                        .ghost()
                        .small()
                        .icon((if copied { Glyph::CHECK } else { Glyph::COPY }).icon())
                        .label(tr(if copied { "Copied!" } else { "Copy to clipboard" }))
                        .on_click(cx.listener(|this, _, _, cx| this.copy_token(cx))),
                )),
            )
            .child(
                buttons().child(selected_by(
                    "webhook-close",
                    Button::new("webhook-close")
                        .primary()
                        .label(tr("Close"))
                        .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                )),
            )
    }
}

impl Render for WebhookDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::current(cx);
        let body = match &self.step {
            Step::Form => self.form_step(palette, cx),
            Step::Token { token, copied } => {
                let (token, copied) = (token.as_str().to_owned(), *copied);
                Self::token_step((&token, copied), palette, cx)
            }
        };
        surface("webhook-dialog", palette, window)
            .key_context("TeamDialog")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .child(body)
            .focus_trap("webhook-dialog-trap", &self.focus)
    }
}
