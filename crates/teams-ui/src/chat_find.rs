//! Find in chat: Ctrl+F (Cmd+F on macOS) in an open chat or channel searches that conversation only, as Teams does
//! (Microsoft's "Search for messages and more in Microsoft Teams": "Find in current chat or channel"; the results show
//! at the right side, under "Find in chat").
//!
//! - **The pane** ([`ChatFind`]) is beside the conversation: its title ("Find in chat", or "Find in channel" in a
//!   channel) and Close over a search box with its Go arrow, then the results. The box has the keyboard when the pane
//!   opens, and again when Ctrl+F is pressed while it is open or a result has opened its message (so the next word
//!   searches, not sends).
//! - **A search** starts on Enter or Go, as Teams' does: the store's messages of this conversation that hold every term
//!   ([`Core::search`] with `within` the conversation), the newest first, each with its sender, time and the text
//!   around the match, the matched terms marked. When the page is full, the older hits come as the list reaches its
//!   end ([`Core::search_before`]). The service's search has no scope of one conversation, so it is not asked.
//! - **The states**: before a search, a hint; while it runs, "Searching…"; a failed one
//!   says so. No hits say "We couldn't find any results for '<query>'", as Teams' search does.
//! - **The keyboard**: Up and Down move through the results while the box has the keyboard, Enter opens the one
//!   highlighted (else searches), Escape closes the pane. A click on a result goes to the message in the conversation
//!   ([`ChatFindEvent::OpenMessage`]); the pane stays open.
//! - Nothing typed leaves the store. Traced: `chat-find opened` and `closed` (the conversation), `shown` (the hits'
//!   ids), never a query or a text.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Local;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, ClickEvent, Context, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollEvent, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, actions, div, px, rgb,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_component::{Sizable as _, Size};

use crate::bridge::Core;
use crate::clock;
use crate::icons::{Glyph, icon_button, selected_by};
use crate::people;
use crate::search::{self, Hit, HitTarget, MAX_HITS};
use crate::theme::{self, Palette};
use crate::trace::{TraceLine, ViewTrace};

actions!(
    teams_ui,
    [
        /// Opens Find in chat over the conversation shown (Teams' Ctrl+F).
        FindInChat
    ]
);

/// The pane's width, px: as the channel's thread pane beside it.
pub const WIDTH: f32 = 360.0;
/// The box's hint.
pub const PLACEHOLDER: &str = "Search for messages";
/// How near the list's end (px) the older hits are read.
const MORE_AT: f32 = 48.0;

/// What the pane tells the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatFindEvent {
    /// Go to a message in the conversation.
    OpenMessage(HitTarget),
    /// The pane closed: the keyboard goes back to the conversation.
    Closed,
}

/// Where a search stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing searched yet.
    Nothing,
    Searching,
    Failed,
    /// The hits, the newest first; `more` when the store may hold older ones.
    Hits {
        hits: Vec<Hit>,
        more: bool,
    },
}

/// Find in chat over one conversation.
pub struct ChatFind {
    core: Arc<dyn Core>,
    trace: Arc<ViewTrace>,
    conversation: String,
    /// The name the hits carry (the chat's or the channel's).
    name: SharedString,
    channel: bool,
    input: Entity<InputState>,
    /// The query searched for, and what it found.
    query: String,
    found: Found,
    highlighted: Option<usize>,
    scroll: ScrollHandle,
    asking: Option<Task<()>>,
    /// A read of the older hits runs.
    reading_more: bool,
    _input: Subscription,
}

impl EventEmitter<ChatFindEvent> for ChatFind {}

impl ChatFind {
    pub fn new(
        core: Arc<dyn Core>,
        trace: Arc<ViewTrace>,
        (conversation, name, channel): (String, SharedString, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let subscription = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            match event {
                InputEvent::PressEnter { .. } => this.enter(cx),
                // a highlight is of the results of the query searched, not of the new text
                InputEvent::Change => this.clear_highlight(cx),
                _ => {}
            }
        });
        trace.record(&TraceLine::new("chat-find", "opened").conversation(&conversation));
        Self {
            core,
            trace,
            conversation,
            name,
            channel,
            input,
            query: String::new(),
            found: Found::Nothing,
            highlighted: None,
            scroll: ScrollHandle::new(),
            asking: None,
            reading_more: false,
            _input: subscription,
        }
    }

    #[must_use]
    pub fn conversation(&self) -> &str {
        &self.conversation
    }

    #[must_use]
    pub fn found(&self) -> &Found {
        &self.found
    }

    /// The hits shown, the newest first.
    #[must_use]
    pub fn hits(&self) -> &[Hit] {
        match &self.found {
            Found::Hits { hits, .. } => hits,
            _ => &[],
        }
    }

    #[must_use]
    pub fn highlighted(&self) -> Option<usize> {
        self.highlighted
    }

    /// The pane's title, as Teams words it.
    #[must_use]
    pub fn title(&self) -> &'static str {
        if self.channel {
            "Find in channel"
        } else {
            "Find in chat"
        }
    }

    #[must_use]
    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).contains_focused(window, cx)
    }

    /// The box takes the keyboard, what it holds selected.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Puts `query` in the box, as typed.
    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value(query.to_owned(), window, cx));
        self.clear_highlight(cx);
    }

    /// Enter: the result highlighted opens, else what is typed is searched.
    pub fn enter(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.highlighted {
            self.open(at, cx);
            return;
        }
        self.search(cx);
    }

    fn clear_highlight(&mut self, cx: &mut Context<Self>) {
        if self.highlighted.take().is_some() {
            cx.notify();
        }
    }

    /// Searches the conversation for what is typed; a query too short searches nothing.
    pub fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.query.clone_from(&query);
        self.highlighted = None;
        self.reading_more = false;
        if !search::searchable(&query) {
            self.asking = None;
            self.found = Found::Hits {
                hits: Vec::new(),
                more: false,
            };
            cx.notify();
            return;
        }
        self.found = Found::Searching;
        self.asking = Some(self.ask(query, None, cx));
        cx.notify();
    }

    /// Reads the hits older than those shown, when the store may hold more. The page starts at the oldest hit's
    /// millisecond, not before it, so that the hits of that same millisecond cut from the last page come too.
    pub fn read_more(&mut self, cx: &mut Context<Self>) {
        let Found::Hits { hits, more: true } = &self.found else {
            return;
        };
        if self.reading_more {
            return;
        }
        let Some(oldest) = hits.last().map(|hit| hit.target.arrival_time) else {
            return;
        };
        self.reading_more = true;
        self.asking = Some(self.ask(self.query.clone(), Some(oldest.saturating_add(1)), cx));
    }

    /// Asks the store for the hits of `query` (older than `before`, when given) and shows them.
    fn ask(&self, query: String, before: Option<i64>, cx: &mut Context<Self>) -> Task<()> {
        let core = Arc::clone(&self.core);
        let (conversation, name, channel) = (self.conversation.clone(), self.name.clone(), self.channel);
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let found = find(&*core, &query, (conversation, name, channel), before).await;
            let _ = this.update(cx, |this, cx| {
                if this.query == query {
                    this.answered(found, before.is_some(), cx);
                }
            });
        })
    }

    fn answered(&mut self, found: Option<Vec<Hit>>, older: bool, cx: &mut Context<Self>) {
        self.asking = None;
        self.reading_more = false;
        let Some(page) = found else {
            if !older {
                self.found = Found::Failed;
            } else if let Found::Hits { more, .. } = &mut self.found {
                *more = false;
            }
            cx.notify();
            return;
        };
        let full = page.len() == MAX_HITS;
        match &mut self.found {
            Found::Hits { hits, more } if older => {
                let known: std::collections::HashSet<String> =
                    hits.iter().map(|hit| hit.target.message.clone()).collect();
                let before = hits.len();
                hits.extend(page.into_iter().filter(|hit| !known.contains(&hit.target.message)));
                // a full page of only the hits shown (one millisecond holding a page) cannot go further
                *more = full && hits.len() > before;
            }
            found => *found = Found::Hits { hits: page, more: full },
        }
        search::trace_hits(&self.trace, "chat-find", self.hits());
        cx.notify();
    }

    /// Up (-1) or Down (1) through the results; Up from the first leaves the results (Enter searches again). Down at
    /// the last reads the older hits.
    pub fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.hits().len();
        if count == 0 {
            return;
        }
        self.highlighted = match (self.highlighted, step > 0) {
            (None, true) => Some(0),
            (None | Some(0), false) => None,
            (Some(at), false) => Some(at - 1),
            (Some(at), true) => Some((at + 1).min(count - 1)),
        };
        if let Some(at) = self.highlighted {
            self.scroll.scroll_to_item(at);
            if at + 1 == count {
                self.read_more(cx);
            }
        }
        cx.notify();
    }

    /// Goes to the result at `at` in the conversation.
    pub fn open(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.hits().get(at) else {
            return;
        };
        let target = hit.target.clone();
        self.highlighted = Some(at);
        cx.emit(ChatFindEvent::OpenMessage(target));
        cx.notify();
    }

    /// Escape, Close: the pane closes.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        self.trace
            .record(&TraceLine::new("chat-find", "closed").conversation(&self.conversation));
        cx.emit(ChatFindEvent::Closed);
    }

    /// The list scrolled: near its end, the older hits are read.
    fn scrolled(&mut self, cx: &mut Context<Self>) {
        let (offset, max) = (self.scroll.offset(), self.scroll.max_offset());
        if max.y > px(0.0) && -offset.y >= max.y - px(MORE_AT) {
            self.read_more(cx);
        }
    }
}

/// The hits of `query` in the conversation (`(id, name, channel)`), older than `before` when given; `None` when the
/// store doesn't answer. A channel's hit names its post, where the channel opens it.
async fn find(
    core: &dyn Core,
    query: &str,
    (id, name, channel): (String, SharedString, bool),
    before: Option<i64>,
) -> Option<Vec<Hit>> {
    let within = vec![id.clone()];
    let found = match before {
        Some(before) => core.search_before(query.to_owned(), within, before, MAX_HITS).await,
        None => core.search(query.to_owned(), within, MAX_HITS).await,
    }
    .ok()?;
    let names = HashMap::from([(id.clone(), name)]);
    let mut hits = search::hits_of(core, found, &names).await;
    if channel {
        let roots: HashMap<String, String> = core.reply_roots(id).await.unwrap_or_default().into_iter().collect();
        for hit in &mut hits {
            hit.target.thread = roots.get(&hit.target.message).cloned();
        }
    }
    Some(hits)
}

impl Render for ChatFind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::current(cx);
        div()
            .debug_selector(|| "chat-find".to_owned())
            .id("chat-find")
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.background))
            .child(self.header(palette, cx))
            .child(self.search_box(palette, cx))
            .child(self.body(palette, cx))
    }
}

impl ChatFind {
    /// Teams' pane header: the title and Close.
    fn header(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let close = selected_by(
            "chat-find-close",
            icon_button("chat-find-close", Glyph::X, "Close")
                .small()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
        );
        div()
            .h(px(48.0))
            .flex_none()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(rgb(palette.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title()),
            )
            .child(close)
    }

    /// The box, its keys (Up, Down, Escape) and Go.
    fn search_box(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let go = selected_by(
            "chat-find-go",
            icon_button("chat-find-go", Glyph::ARROW_RIGHT, "Search")
                .small()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.search(cx))),
        );
        let field = div()
            .debug_selector(|| "chat-find-box".to_owned())
            .id("chat-find-box")
            .h(px(32.0))
            .pl_3()
            .pr_1()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.move_highlight(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.move_highlight(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                this.close(cx);
                cx.stop_propagation();
            }))
            .child(
                Glyph::SEARCH
                    .icon()
                    .size(px(16.0))
                    .text_color(rgb(palette.muted_foreground)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.input).appearance(false).aria_label(PLACEHOLDER)),
            )
            .child(go);
        div().flex_none().px_4().py_3().child(field)
    }

    /// The results, or the state the search is in.
    fn body(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        match &self.found {
            Found::Nothing => state(
                (Glyph::SEARCH, "Find messages in this conversation"),
                "Type a word, then press Enter",
                palette,
            ),
            Found::Searching => state((Glyph::LOADING, "Searching…"), "", palette),
            Found::Failed => state(
                (Glyph::CIRCLE_ALERT, "The search didn't answer"),
                "Search again in a moment",
                palette,
            ),
            Found::Hits { hits, .. } if hits.is_empty() => state(
                (
                    Glyph::SEARCH,
                    format!("We couldn't find any results for '{}'", self.query),
                ),
                "Check for spelling or try searching for another term",
                palette,
            ),
            Found::Hits { hits, .. } => self.results(hits, palette, cx),
        }
    }

    fn results(&self, hits: &[Hit], palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let cycle = clock::cycle(cx);
        let now = Local::now();
        let rows: Vec<AnyElement> = hits
            .iter()
            .enumerate()
            .map(|(at, hit)| {
                let when = clock::list_time(hit.target.arrival_time, &now, cycle);
                result_row(at, hit, when, self.highlighted == Some(at), palette)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open(at, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "chat-find-results".to_owned())
            .id("chat-find-results")
            .flex_1()
            .min_h_0()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| this.scrolled(cx)))
            .children(rows)
            .into_any_element()
    }
}

/// One result: the sender's face, name and time over the text around the match, the matched terms marked.
fn result_row(at: usize, hit: &Hit, when: String, highlighted: bool, palette: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .debug_selector(move || format!("chat-find-result-{at}"))
        .id(SharedString::from(format!("chat-find-result-{at}")))
        .w_full()
        .px_3()
        .py_2()
        .flex()
        .gap_3()
        .rounded_md()
        .cursor_pointer()
        .when(highlighted, |row| row.bg(rgb(palette.selected)))
        .hover(move |row| row.bg(rgb(palette.hover)))
        .child(people::avatar(Some(&hit.sender), None, Size::Small))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(hit.sender.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(rgb(palette.muted_foreground))
                                .child(when),
                        ),
                )
                .child(div().text_sm().line_clamp(3).child(crate::global_search::marked(
                    &hit.snippet,
                    &hit.matched,
                    palette,
                ))),
        )
}

/// A state of the pane with no results: an icon in a tinted circle, a title and a hint.
fn state((glyph, title): (Glyph, impl Into<SharedString>), hint: &'static str, palette: Palette) -> AnyElement {
    div()
        .debug_selector(|| "chat-find-state".to_owned())
        .w_full()
        .px_6()
        .pt_12()
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .text_center()
        .text_color(rgb(palette.muted_foreground))
        .child(
            div()
                .size(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(palette.selected))
                .text_color(rgb(palette.brand))
                .child(glyph.icon().size(px(22.0))),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.foreground))
                .child(title.into()),
        )
        .when(!hint.is_empty(), |state| state.child(div().text_sm().child(hint)))
        .into_any_element()
}
