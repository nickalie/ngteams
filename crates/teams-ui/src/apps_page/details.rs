//! An app's details, as Teams' store dialog shows them: its picture, name and maker; Add (for the account itself),
//! which then opens its bot's chat as Teams does (Workflows: the app on its Home), or Open once added when it has a
//! bot (as after Add); "Add to a chat" and "Add to a team" when its definition allows them; its rating; for an agent,
//! Teams' sparkles and "Includes an agent and uses AI"; what it is, its HTML drawn as sanitized rich text, else its
//! plain text with its lines; "Capabilities in Teams"; "Permissions overview"; its details; and "By using <app>, you
//! agree to the privacy policy, terms of use, and permissions." with its links.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AsyncApp, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    WeakEntity, Window, div, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Disableable as _, FocusTrapElement as _};
use teams_proto::{AppCapability, Rating, StoreApp, TeamWrite};

use super::{agent_mark, app_picture, ratings_count, stars};
use crate::bridge::Core;
use crate::icons::{Glyph, icon_button, selected_by};
use crate::l10n::{plural, tr, trf};
use crate::rich_text::{self, Mentions, Rendered};
use crate::team_dialogs::{AddedTo, TeamDialogEvent, problem};
use crate::theme::{self, Palette};

/// What the dialog knows of the app beyond its definition.
#[derive(Clone, Debug, Default)]
pub struct DetailsContext {
    /// The store's rating of it.
    pub rating: Option<Rating>,
    /// Whether the account added it for itself.
    pub added: bool,
    /// The chat with its bot, when the chat list has one: Open opens it (Workflows: the app on its Home instead).
    pub bot_chat: Option<String>,
    /// Its picture, once drawable.
    pub picture: Option<Arc<RenderImage>>,
}

/// An app's details (see the module docs).
pub struct AppDetailsDialog {
    core: Arc<dyn Core>,
    store: StoreApp,
    known: DetailsContext,
    /// Its long description, laid out once.
    about: Option<Arc<Rendered>>,
    adding: bool,
    /// Whether an Add went through while the dialog was open.
    changed: bool,
    failed: bool,
    working: Option<Task<()>>,
    focus: FocusHandle,
}

impl EventEmitter<TeamDialogEvent> for AppDetailsDialog {}

impl AppDetailsDialog {
    /// The dialog on `store`.
    pub fn new(
        core: Arc<dyn Core>,
        store: StoreApp,
        known: DetailsContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let about = store.definition.long_description().map(about);
        let dialog = Self {
            core,
            store,
            known,
            about,
            adding: false,
            changed: false,
            failed: false,
            working: None,
            focus,
        };
        dialog.ask_picture(cx);
        dialog
    }

    /// Reads the app's picture when the dialog wasn't given it (opened from its bot's chat, not the store).
    fn ask_picture(&self, cx: &mut Context<Self>) {
        let Some(url) = self
            .store
            .definition
            .large_image_url()
            .filter(|_| self.known.picture.is_none())
        else {
            return;
        };
        let reply = self.core.app_picture(url.to_owned());
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let Ok(Some(bytes)) = reply.await else { return };
            let decoded = cx
                .background_executor()
                .spawn(async move { crate::inline::decode_app_tile(&bytes, super::DECODED_SIDE) })
                .await;
            let Some((image, _)) = decoded else { return };
            let _ = this.update(cx, |this, cx| {
                this.known.picture = Some(Arc::new(image));
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the account has the app now.
    #[must_use]
    pub fn added(&self) -> bool {
        self.known.added
    }

    /// Add: the app for the account itself.
    pub fn add(&mut self, cx: &mut Context<Self>) {
        if self.core.read_only() || self.adding {
            return;
        }
        self.adding = true;
        self.failed = false;
        cx.notify();
        let reply = self.core.team_write(
            TeamWrite::AddPersonalApp {
                app: self.store.definition.clone(),
            },
            None,
        );
        self.working = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = reply.await;
            let _ = this.update(cx, |this, cx| {
                this.adding = false;
                if answer.is_ok() {
                    this.added_now(cx);
                } else {
                    this.failed = true;
                }
                cx.notify();
            });
        }));
    }

    fn added_now(&mut self, cx: &mut Context<Self>) {
        self.known.added = true;
        self.changed = true;
        // Teams opens the bot's chat at once after Add
        if let Some(bot) = self.store.definition.personal_bot() {
            cx.emit(TeamDialogEvent::AppAdded {
                words: tr("App added"),
                then: AddedTo::BotChat(bot),
            });
        }
    }

    /// Open: the chat with its bot; Workflows itself, as Teams opens it.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        let bot = self.store.definition.personal_bot();
        let workflows = bot
            .as_ref()
            .is_some_and(|bot| crate::workflows_app::is_workflows_bot(bot.as_str()));
        let chat = self.known.bot_chat.clone().filter(|_| !workflows);
        match (chat, bot) {
            (Some(chat), _) => cx.emit(TeamDialogEvent::OpenChat(chat)),
            (None, Some(bot)) => cx.emit(TeamDialogEvent::OpenAdded(AddedTo::BotChat(bot))),
            (None, None) => {}
        }
    }

    /// "Add to a chat" (`team` false) or "Add to a team": the place's picker in the dialog's place. Not while an Add
    /// is in flight: the picker drops the dialog and its reply, and the store would not read the account's apps again.
    pub fn add_to(&mut self, team: bool, cx: &mut Context<Self>) {
        if self.adding {
            return;
        }
        cx.emit(TeamDialogEvent::AddAppTo {
            app: Box::new(self.store.clone()),
            team,
            changed: self.changed,
        });
    }

    /// The dialog closes, the store reading the account's apps again when one was added. Not while an Add is in
    /// flight: the close drops the dialog and its reply, and the store would not read the account's apps again.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.adding {
            return;
        }
        if self.changed {
            cx.emit(TeamDialogEvent::AppsChanged { words: tr("App added") });
        } else {
            cx.emit(TeamDialogEvent::Closed);
        }
    }

    fn actions(&self, cx: &mut Context<Self>) -> gpui::Div {
        let places = self.store.definition.places();
        let read_only = self.core.read_only();
        let mut actions = div().flex().items_center().gap_2();
        let opens = self.known.bot_chat.is_some() || self.store.definition.personal_bot().is_some();
        if self.known.added && opens {
            actions = actions.child(selected_by(
                "app-details-open",
                Button::new("app-details-open")
                    .primary()
                    .label(tr("Open"))
                    .on_click(cx.listener(|this, _, _, cx| this.open(cx))),
            ));
        } else if self.known.added {
            actions = actions.child(selected_by(
                "app-details-added",
                Button::new("app-details-added")
                    .outline()
                    .icon(Glyph::CHECK.icon())
                    .label(tr("Added"))
                    .disabled(true),
            ));
        } else if places.personal && !read_only {
            actions = actions.child(selected_by(
                "app-details-add",
                Button::new("app-details-add")
                    .primary()
                    .label(tr(if self.adding { "Adding…" } else { "Add" }))
                    .disabled(self.adding)
                    .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
            ));
        }
        if !read_only {
            if places.chat {
                actions = actions.child(selected_by(
                    "app-details-add-chat",
                    Button::new("app-details-add-chat")
                        .outline()
                        .label(tr("Add to a chat"))
                        .disabled(self.adding)
                        .on_click(cx.listener(|this, _, _, cx| this.add_to(false, cx))),
                ));
            }
            if places.team {
                actions = actions.child(selected_by(
                    "app-details-add-team",
                    Button::new("app-details-add-team")
                        .outline()
                        .label(tr("Add to a team"))
                        .disabled(self.adding)
                        .on_click(cx.listener(|this, _, _, cx| this.add_to(true, cx))),
                ));
            }
        }
        actions
    }

    fn head(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex_none()
            .flex()
            .items_start()
            .gap_4()
            .child(app_picture(&self.store, self.known.picture.clone(), 64.0, palette))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .debug_selector(|| "app-details-name".to_owned())
                                    .child(self.store.app.name.clone()),
                            )
                            .children(agent_mark(&self.store, 18.0, palette)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette.muted_foreground))
                            .child(self.store.app.developer.clone()),
                    )
                    .child(div().pt_2().child(self.actions(cx)))
                    .when(self.failed, |head| {
                        head.child(problem(
                            "app-details-problem",
                            "The app wasn't added. Please try again.",
                        ))
                    }),
            )
            .child(selected_by(
                "app-details-close",
                icon_button("app-details-close", Glyph::X, "Close")
                    .disabled(self.adding)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            ))
    }

    /// The facts row: the rating, or "No ratings yet" as the app's tile says, and where it works.
    fn stats(&self, palette: Palette) -> gpui::Div {
        let stat = |selector: &'static str, big: String, small: Option<String>| {
            div()
                .debug_selector(move || selector.to_owned())
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .child(div().font_weight(gpui::FontWeight::BOLD).child(big))
                .children(small.map(|small| div().text_xs().text_color(rgb(palette.muted_foreground)).child(small)))
        };
        let rating = match self.known.rating.filter(|rating| rating.count > 0 || rating.tenths > 0) {
            Some(rating) => stat(
                "app-details-rating",
                format!("★ {}", stars(rating)),
                Some(ratings_count(rating.count)),
            ),
            None => stat("app-details-no-ratings", tr("No ratings yet").to_owned(), None),
        };
        div()
            .debug_selector(|| "app-details-stats".to_owned())
            .py_3()
            .flex()
            .border_t_1()
            .border_b_1()
            .border_color(rgb(palette.border))
            .child(rating)
            .children(self.store.definition.is_agent().then(|| {
                div()
                    .debug_selector(|| "app-details-agent".to_owned())
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(Glyph::SPARKLES.icon().size(px(16.0)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.muted_foreground))
                            .child(tr("Includes an agent and uses AI")),
                    )
            }))
            .child(stat(
                "app-details-works-in",
                tr("Works in").to_owned(),
                Some(match self.store.definition.works_in() {
                    "Teams" => "Teams".to_owned(),
                    other => tr(other).to_owned(),
                }),
            ))
    }

    fn capabilities(&self, palette: Palette) -> Option<gpui::Div> {
        let capabilities = self.store.definition.capabilities();
        if capabilities.is_empty() {
            return None;
        }
        let tiles = capabilities.into_iter().map(|capability| {
            let glyph = match capability {
                AppCapability::Agent => Glyph::SPARKLES,
                AppCapability::Bot => Glyph::BOT,
                AppCapability::Messaging => Glyph::MESSAGE,
                AppCapability::PersonalApp => Glyph::USER,
                AppCapability::Tab => Glyph::FILE,
            };
            div()
                .w(px(230.0))
                .flex()
                .gap_2()
                .child(glyph.icon().size(px(16.0)).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().font_weight(gpui::FontWeight::BOLD).child(tr(capability.name())))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(palette.muted_foreground))
                                .child(tr(capability.line())),
                        ),
                )
        });
        Some(
            div()
                .debug_selector(|| "app-details-capabilities".to_owned())
                .flex()
                .flex_col()
                .gap_2()
                .child(heading("Capabilities in Teams"))
                .child(
                    div()
                        .p_4()
                        .flex()
                        .flex_wrap()
                        .gap_4()
                        .rounded_lg()
                        .bg(rgb(palette.hover))
                        .children(tiles),
                ),
        )
    }

    fn permissions(&self, palette: Palette) -> Option<gpui::Div> {
        let overview = self.store.definition.permission_overview();
        if overview.reads.is_empty() && overview.actions.is_empty() {
            return None;
        }
        let list = |title: &'static str, items: &[&'static str]| {
            (!items.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(tr(title)))
                    .children(items.iter().map(|item| {
                        div()
                            .pl_2()
                            .flex()
                            .gap_2()
                            .text_sm()
                            .text_color(rgb(palette.muted_foreground))
                            .child("•")
                            .child(tr(item))
                    }))
            })
        };
        Some(
            div()
                .debug_selector(|| "app-details-permissions".to_owned())
                .flex()
                .flex_col()
                .gap_2()
                .child(heading("Permissions overview"))
                .children(list("Permission to read and access:", &overview.reads))
                .children(list("Permission to perform these actions:", &overview.actions)),
        )
    }

    fn facts(&self, palette: Palette) -> gpui::Div {
        let definition = &self.store.definition;
        let fact = |name: &'static str, value: String| {
            div()
                .flex()
                .gap_4()
                .text_sm()
                .child(
                    div()
                        .w(px(120.0))
                        .text_color(rgb(palette.muted_foreground))
                        .child(tr(name)),
                )
                .child(div().flex_1().child(value))
        };
        let languages = match definition.language_count() {
            0 => None,
            count => Some(plural(count as u64, "{0} language", "{0} languages")),
        };
        div()
            .debug_selector(|| "app-details-facts".to_owned())
            .flex()
            .flex_col()
            .gap_1()
            .child(heading("Details"))
            .child(fact("Created by", self.store.app.developer.clone()))
            .children(definition.version().map(|version| fact("Version", version.to_owned())))
            .children(languages.map(|languages| fact("Languages", languages)))
    }

    fn terms(&self, palette: Palette) -> gpui::Div {
        let definition = &self.store.definition;
        let link = |id: &'static str, words: &'static str, url: Option<&str>| -> AnyElement {
            match url {
                Some(url) => {
                    let url = url.to_owned();
                    div()
                        .id(id)
                        .debug_selector(move || id.to_owned())
                        .text_color(rgb(palette.brand))
                        .underline()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| cx.open_url(&url))
                        .child(tr(words))
                        .into_any_element()
                }
                None => div().child(tr(words)).into_any_element(),
            }
        };
        div()
            .debug_selector(|| "app-details-terms".to_owned())
            .flex_none()
            .pt_3()
            .border_t_1()
            .border_color(rgb(palette.border))
            .flex()
            .flex_wrap()
            .text_sm()
            .child(trf("By using {0}, you agree to the", &[&self.store.app.name]))
            .child("\u{a0}")
            .child(link("app-details-privacy", "privacy policy", definition.privacy_url()))
            .child(",\u{a0}")
            .child(link("app-details-terms-of-use", "terms of use", definition.terms_url()))
            .child(tr(", and permissions."))
    }
}

/// A long description as Teams draws it: its HTML (`<p>`, `<b>`, `<a>`, `<br>`) as sanitized rich text, else its
/// plain text with its lines.
fn about(text: &str) -> Arc<Rendered> {
    let rich = if has_markup(text) {
        teams_proto::chat::parse_html(text)
    } else {
        teams_proto::chat::RichText::plain(text)
    };
    Arc::new(rich_text::layout(&rich, &Mentions::default()))
}

/// The tags store descriptions are written in, and the other tags that `parse_html` draws.
const DESCRIPTION_TAGS: [&str; 24] = [
    "p",
    "br",
    "b",
    "strong",
    "i",
    "em",
    "u",
    "a",
    "ul",
    "ol",
    "li",
    "div",
    "span",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "blockquote",
    "s",
    "strike",
    "del",
];

/// The empty tags that `parse_html` drops, or draws as a picture placeholder: a description with only these is HTML too.
const SANITIZED_TAGS: [&str; 6] = ["img", "frame", "embed", "meta", "link", "base"];

/// The tags that `parse_html` drops with their content. HTML reads an unclosed one to the end of the text, so only one
/// with its closing tag makes a description HTML: else "new <title>" would hide the rest of a plain description.
const SANITIZED_PAIRED_TAGS: [&str; 10] = [
    "script", "style", "template", "iframe", "frameset", "object", "noembed", "noframes", "head", "title",
];

/// Whether `text` holds one of [`DESCRIPTION_TAGS`] or [`SANITIZED_TAGS`], or one of [`SANITIZED_PAIRED_TAGS`] with
/// its closing tag: plain text has `&` ("Q&A") and `<` ("use <your name>") of its own, and its line feeds are lines,
/// which HTML would join.
fn has_markup(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let closed = |name: &str| lower.contains(&format!("</{}", name.to_ascii_lowercase()));
    text.match_indices('<').any(|(at, _)| {
        let tag = text[at + 1..].strip_prefix('/').unwrap_or(&text[at + 1..]);
        let name_end = tag.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(tag.len());
        let (name, rest) = tag.split_at(name_end);
        let known = |tags: &[&str]| tags.iter().any(|known| known.eq_ignore_ascii_case(name));
        (known(&DESCRIPTION_TAGS) || known(&SANITIZED_TAGS) || (known(&SANITIZED_PAIRED_TAGS) && closed(name)))
            && rest.starts_with(['>', ' ', '/', '\t', '\n'])
    })
}

fn heading(words: &'static str) -> gpui::Div {
    div().text_lg().font_weight(gpui::FontWeight::BOLD).child(tr(words))
}

impl Render for AppDetailsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::current(cx);
        let definition = &self.store.definition;
        let about = div()
            .flex()
            .flex_col()
            .gap_1()
            .children(definition.short_description().map(|line| {
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(SharedString::from(line.to_owned()))
            }))
            .children(self.about.as_ref().map(|rendered| {
                div()
                    .text_sm()
                    .debug_selector(|| "app-details-about".to_owned())
                    .child(rich_text::render(
                        &SharedString::from("app-details-about-text"),
                        rendered,
                        palette,
                    ))
            }));
        let body = div()
            .id("app-details-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.stats(palette))
            .child(about)
            .children(self.capabilities(palette))
            .children(self.permissions(palette))
            .child(self.facts(palette));
        crate::team_dialogs::surface("app-details", palette, window)
            .w(px(820.0))
            .key_context("TeamDialog")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .child(self.head(palette, cx))
            .child(body)
            .child(self.terms(palette))
            .focus_trap("app-details-trap", &self.focus)
    }
}

#[cfg(test)]
mod tests {
    use super::about;

    fn lines(text: &str) -> Vec<String> {
        about(text)
            .blocks
            .iter()
            .flat_map(crate::rich_text::Block::plain_lines)
            .collect()
    }

    #[test]
    fn an_html_description_shows_its_text_and_no_tags() {
        let lines = lines(
            "<p>Made-up intro.</p><b>Warning</b><p>Made-up warning.</p>\
             <a href='https://example.com/more'>Learn more</a><br/><br/><b>Made-up</b><p>Made-up end &amp; more.</p>",
        );
        let text = lines.join("\n");
        assert!(!text.contains('<') && !text.contains("&amp;"), "{text}");
        for words in ["Made-up intro.", "Warning", "Learn more", "Made-up end & more."] {
            assert!(text.contains(words), "{words} in {text}");
        }
    }

    #[test]
    fn a_description_with_only_dropped_tags_shows_no_tags_and_no_picture_url() {
        let text =
            lines("Made-up text.<img src='https://example.com/x.png' onerror='x()'><script>x()</script>").join("\n");
        assert!(
            !text.contains('<') && !text.contains("example.com") && !text.contains("x()"),
            "{text}"
        );
        assert!(text.contains("Made-up text."), "{text}");
    }

    #[test]
    fn a_plain_description_keeps_its_lines() {
        assert_eq!(lines("Line one\nLine two").join("\n"), "Line one\nLine two");
    }

    #[test]
    fn a_plain_description_with_its_own_ampersand_and_angle_keeps_its_lines_and_words() {
        assert_eq!(
            lines("Polls & surveys\nFeatures:\n- Quick polls\nType <your name> or a<b").join("\n"),
            "Polls & surveys\nFeatures:\n- Quick polls\nType <your name> or a<b"
        );
    }

    #[test]
    fn a_plain_description_with_an_unclosed_raw_text_tag_keeps_its_lines_and_words() {
        let plain = "Type \"new <title>\" to create a task.\nType \"list\" to see them.";
        assert_eq!(lines(plain).join("\n"), plain);
    }

    #[test]
    fn markup_is_one_of_the_description_tags() {
        for html in [
            "<p>x</p>",
            "x<br/>y",
            "x<BR>y",
            "<a href='https://example.com'>x</a>",
            "x</b>",
            "<li\n>x",
            "<h2>x</h2>",
            "x<hr>y",
            "<blockquote>x</blockquote>",
            "<del>x</del>",
            "<img src='https://example.com/x.png' onerror='x()'>",
            "<script>x()</script>",
        ] {
            assert!(super::has_markup(html), "{html}");
        }
        for plain in [
            "Q&A",
            "a<b",
            "use <your name>",
            "<pre>",
            "x <",
            "<",
            "new <title> or <style>",
        ] {
            assert!(!super::has_markup(plain), "{plain}");
        }
    }
}
