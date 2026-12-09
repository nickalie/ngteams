//! Find in chat as Teams draws it: the title and Close, the box, the row of filters and their popups, then the
//! results grouped by month, or the state of the search.

use chrono::{DateTime, Datelike as _, Local, TimeZone as _};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Render, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, Window, div, px, rgb,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::date_picker::DatePicker;
use gpui_component::input::{Escape, Input, MoveDown};
use gpui_component::{Disableable as _, Sizable as _, Size};
use teams_proto::FoundFile;
use teams_proto::chat::FileKind;

use super::filters::{DateFilter, Kind, Person, Popup};
use super::{ChatFind, FindHit, Found, PLACEHOLDER, Placed, WIDTH};
use crate::icons::{Glyph, icon_button, selected_by};
use crate::l10n::{dates, tr, trc, trf};
use crate::people;
use crate::search;
use crate::theme::{self, Palette};

/// Teams' mark on a matched word (Fluent's marigold), in either theme.
const MARK: u32 = 0x00ea_a300;
const ON_MARK: u32 = 0x0024_2424;
/// The filters' pills, px high.
const PILL: f32 = 24.0;

impl Render for ChatFind {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .bg(rgb(palette.surface))
            .child(self.header(palette, cx))
            .child(self.search_box(palette, cx))
            .child(self.pills(palette, cx))
            .child(self.body(palette, window, cx))
    }
}

impl ChatFind {
    /// The title and Close.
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
            .pl_4()
            .pr_2()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "chat-find-title".to_owned())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.foreground))
                    .child(tr(self.title())),
            )
            .child(close)
    }

    /// The box: the search mark, or Clear once text is in it; Down gives the results the keyboard.
    fn search_box(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let typed = !self.input.read(cx).value().is_empty();
        let end = if typed {
            selected_by(
                "chat-find-clear",
                Button::new("chat-find-clear")
                    .ghost()
                    .small()
                    .label(tr("Clear"))
                    .text_color(rgb(palette.brand))
                    .accessibility_label(tr("Clear query"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.clear(window, cx))),
            )
            .into_any_element()
        } else {
            div()
                .flex_none()
                .pr_1()
                .child(
                    Glyph::SEARCH
                        .icon()
                        .size(px(16.0))
                        .text_color(rgb(palette.muted_foreground)),
                )
                .into_any_element()
        };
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
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.enter_results(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.popup.is_some() {
                    this.close_popup(cx);
                } else {
                    this.close(cx);
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.input).appearance(false).aria_label(tr(PLACEHOLDER))),
            )
            .child(end);
        div().flex_none().px_4().pb_2().child(field)
    }

    /// The filters' row: the kind, then the filters on (as chips), then the others.
    fn pills(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut on: Vec<AnyElement> = Vec::new();
        let mut off: Vec<AnyElement> = Vec::new();
        let mut place = |active: bool, pill: AnyElement| if active { on.push(pill) } else { off.push(pill) };
        place(self.filters.date.is_some(), self.date_pill(palette, cx));
        if self.filters.kind == Kind::Messages {
            place(self.filters.from.is_some(), self.sender_pill(palette, cx));
            let toggles = [
                (
                    "attachment",
                    Glyph::PAPERCLIP,
                    "Has attachment",
                    self.filters.attachment,
                ),
                ("mentions", Glyph::AT_SIGN, "Mentions me", self.filters.mentions),
            ];
            for (key, glyph, tip, active) in toggles {
                place(active, toggle_pill(key, (glyph, tip), active, palette, cx));
            }
        }
        div()
            .relative()
            .flex_none()
            .px_4()
            .pb_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(self.kind_pill(palette, cx))
            .children(on)
            .children(off)
    }

    fn kind_pill(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let glyph = match self.filters.kind {
            Kind::Messages => Glyph::CHAT,
            Kind::Files => Glyph::FILE,
        };
        pill("chat-find-kind", palette, true)
            .child(glyph.icon().size(px(14.0)))
            .child(tr(self.filters.kind.label()))
            .when(!self.searched.is_channel(), |pill| {
                pill.child(Glyph::CHEVRON_DOWN.icon().size(px(12.0)))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_popup("kind", window, cx)))
            })
            .children(self.popup_panel("kind", palette, cx))
            .into_any_element()
    }

    fn date_pill(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(date) = self.filters.date else {
            return pill("chat-find-date", palette, false)
                .child(tr("Date"))
                .child(Glyph::CHEVRON_DOWN.icon().size(px(12.0)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_popup("date", window, cx)))
                .children(self.popup_panel("date", palette, cx))
                .into_any_element();
        };
        pill("chat-find-date", palette, true)
            .child(chip_remove(
                "chat-find-date-remove",
                "Remove date filter",
                palette,
                cx,
                |this, cx| {
                    this.set_date(None, cx);
                },
            ))
            .child(date.label())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_popup("date", window, cx)))
            .children(self.popup_panel("date", palette, cx))
            .into_any_element()
    }

    fn sender_pill(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(person) = &self.filters.from else {
            return pill("chat-find-from", palette, false)
                .child(tr("From"))
                .child(Glyph::CHEVRON_DOWN.icon().size(px(12.0)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_popup("from", window, cx)))
                .children(self.popup_panel("from", palette, cx))
                .into_any_element();
        };
        pill("chat-find-from", palette, true)
            .child(chip_remove(
                "chat-find-from-remove",
                "Remove person filter",
                palette,
                cx,
                |this, cx| {
                    this.set_from(None, cx);
                },
            ))
            .child(people::avatar(
                Some(&person.name),
                person.picture.as_ref(),
                Size::Size(px(16.0)),
            ))
            .child(person.name.clone())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_popup("from", window, cx)))
            .children(self.popup_panel("from", palette, cx))
            .into_any_element()
    }

    /// Pill `key`'s popup when it is open: under the pill, over the results, kept in the window.
    fn popup_panel(&self, key: &'static str, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.popup()? != key {
            return None;
        }
        let body = match self.popup.as_ref()? {
            Popup::Kind => self.kind_menu(palette, cx),
            Popup::Date { from, to, .. } => self.date_menu((from, to), palette, cx),
            Popup::From { filter } => self.sender_menu(filter, palette, cx),
        };
        let panel = div()
            .debug_selector(move || format!("chat-find-popup-{key}"))
            .id("chat-find-popup")
            .mt(px(PILL + 4.0))
            .w(px(252.0))
            .p_1()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface))
            .shadow_lg()
            .occlude()
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                this.close_popup(cx);
                cx.stop_propagation();
            }))
            .child(body);
        let anchored = gpui::anchored().snap_to_window_with_margin(px(8.0)).child(panel);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(gpui::deferred(anchored).with_priority(1))
                .into_any_element(),
        )
    }

    fn kind_menu(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let rows = [Kind::Messages, Kind::Files].map(|kind| {
            menu_row(
                format!("chat-find-kind-{}", kind.key()),
                palette,
                Some(self.filters.kind == kind),
            )
            .child(tr(kind.label()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_kind(kind, cx)))
            .into_any_element()
        });
        div().flex().flex_col().children(rows).into_any_element()
    }

    fn date_menu(
        &self,
        (from, to): (
            &gpui::Entity<gpui_component::date_picker::DatePickerState>,
            &gpui::Entity<gpui_component::date_picker::DatePickerState>,
        ),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let presets = DateFilter::PRESETS.map(|date| {
            menu_row(format!("chat-find-date-{}", date.key()), palette, None)
                .when(self.filters.date == Some(date), |row| row.bg(rgb(palette.selected)))
                .child(date.label())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_date(Some(date), cx)))
                .into_any_element()
        });
        let field = |label: &'static str, picker| {
            div()
                .px_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.muted_foreground))
                        .child(tr(label)),
                )
                .child(selected_by(
                    format!("chat-find-date-{}", label.to_lowercase()),
                    DatePicker::new(picker)
                        .placeholder(tr("Select a date"))
                        .small()
                        .w_full(),
                ))
        };
        let buttons = div()
            .px_2()
            .pt_2()
            .pb_1()
            .flex()
            .justify_end()
            .gap_2()
            .child(selected_by(
                "chat-find-date-clear",
                Button::new("chat-find-date-clear")
                    .small()
                    .outline()
                    .label(tr("Clear"))
                    .disabled(self.filters.date.is_none() && !self.days_picked(cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_date(None, cx))),
            ))
            .child(selected_by(
                "chat-find-date-apply",
                Button::new("chat-find-date-apply")
                    .small()
                    .primary()
                    .label(tr("Apply"))
                    .disabled(!self.days_picked(cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.apply_days(cx))),
            ));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(presets)
            .child(div().my_1().h(px(1.0)).bg(rgb(palette.border)))
            .child(field("From", from))
            .child(field(trc("date range", "To"), to))
            .child(buttons)
            .into_any_element()
    }

    fn sender_menu(
        &self,
        filter: &gpui::Entity<gpui_component::input::InputState>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.filters.from.as_ref().map(|person| person.mri.clone());
        let rows: Vec<AnyElement> = self
            .people_listed(cx)
            .into_iter()
            .enumerate()
            .map(|(at, person)| person_row(at, &person, chosen.as_deref(), palette, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .debug_selector(|| "chat-find-from-filter".to_owned())
                    .m_1()
                    .h(px(28.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        Input::new(filter)
                            .appearance(false)
                            .small()
                            .aria_label(tr("Filter by person")),
                    ),
            )
            .child(div().max_h(px(240.0)).flex().flex_col().children(rows))
            .into_any_element()
    }

    /// The results, or the state the search is in.
    fn body(&self, palette: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let content = match &self.found {
            Found::Nothing => self.start_state(palette),
            Found::Searching => state(None, "Searching…", "", palette),
            Found::Failed => state(
                Some(Glyph::CIRCLE_ALERT),
                "The search didn't answer",
                "Search again in a moment.",
                palette,
            ),
            Found::Hits { hits, more: true } if hits.is_empty() => state(None, "Searching…", "", palette),
            Found::Hits { hits, .. } if hits.is_empty() => self.no_results(palette),
            Found::Files { files, .. } if files.is_empty() => self.no_results(palette),
            Found::Hits { hits, .. } => self.message_list(hits, palette, window, cx),
            Found::Files { files, .. } => self.file_list(files, palette, window, cx),
        };
        div()
            .id("chat-find-body")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(rgb(palette.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| this.close_popup(cx)),
            )
            .child(content)
            .when(self.fills(), |body| body.relative().child(Self::measure_list(cx)))
            .into_any_element()
    }

    /// An empty element after the list: once the list is laid out, a list with no scroll range reads on.
    fn measure_list(cx: &Context<Self>) -> AnyElement {
        let find = cx.weak_entity();
        gpui::canvas(
            move |_, _, cx| {
                cx.defer(move |cx| {
                    let _ = find.update(cx, ChatFind::fill);
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_0()
        .into_any_element()
    }

    fn start_state(&self, palette: Palette) -> AnyElement {
        let (title, hint) = if self.searched.is_channel() {
            (
                "Search in this channel",
                "Find messages, files, and URLs shared in this channel.",
            )
        } else {
            (
                "Search in this chat",
                "Find messages, files, and URLs shared in this chat.",
            )
        };
        state(Some(Glyph::SEARCH), title, hint, palette)
    }

    fn no_results(&self, palette: Palette) -> AnyElement {
        if self.searched.is_channel() {
            state(
                Some(Glyph::SEARCH),
                "We couldn't find any results in this channel",
                "Check for spelling, try another search keyword, or search in another channel.",
                palette,
            )
        } else {
            div()
                .debug_selector(|| "chat-find-state".to_owned())
                .px_4()
                .pt_4()
                .text_size(px(14.0))
                .text_color(rgb(palette.foreground))
                .child(tr(
                    "No results found in this chat. Check for spelling and try another keyword.",
                ))
                .into_any_element()
        }
    }

    /// The list: the keyboard's Up, Down, Enter and Escape; the next page read near its end.
    fn list(&self, rows: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        div()
            .debug_selector(|| "chat-find-results".to_owned())
            .id("chat-find-results")
            .key_context("ChatFindResults")
            .track_focus(&self.list)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| this.scrolled(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.list_key(event.keystroke.key.as_str(), window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(rows)
            .into_any_element()
    }

    /// A key on the results; whether it was the list's.
    fn list_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "up" => self.move_highlight(-1, window, cx),
            "down" => self.move_highlight(1, window, cx),
            "enter" => self.open_highlighted(cx),
            "escape" => self.close(cx),
            _ => return false,
        }
        true
    }

    fn message_list(&self, hits: &[FindHit], palette: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let now = Local::now();
        let focused = self.results_focused(window);
        let mut month = None;
        let rows = hits
            .iter()
            .enumerate()
            .map(|(at, hit)| {
                let group = month_label(hit.hit.target.arrival_time, &now);
                let header = (month.as_ref() != Some(&group)).then(|| group.clone());
                month = Some(group);
                let picture = self.picture(hit.sender.as_deref());
                let shown = Shown {
                    highlighted: self.highlighted == Some(at),
                    focused,
                };
                let row = message_row(at, hit, (picture, shown), palette).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.list.focus(window, cx);
                        this.open(at, cx);
                    },
                ));
                grouped(header, row.into_any_element(), palette)
            })
            .collect();
        self.list(rows, cx)
    }

    fn file_list(&self, files: &[FoundFile], palette: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.results_focused(window);
        let rows = files
            .iter()
            .enumerate()
            .map(|(at, file)| {
                let marked = search::marked_terms(&file.name, &self.query);
                file_row(at, file, &marked, (self.highlighted == Some(at), focused), palette)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.list.focus(window, cx);
                        this.open(at, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        self.list(rows, cx)
    }
}

/// How a row is shown: highlighted, and whether the list holds the keyboard.
#[derive(Clone, Copy)]
struct Shown {
    highlighted: bool,
    focused: bool,
}

/// A pill of the filters' row; `on` fills it with the brand colour.
fn pill(selector: &'static str, palette: Palette, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .debug_selector(move || selector.to_owned())
        .id(selector)
        .relative()
        .h(px(PILL))
        .px_2()
        .flex()
        .flex_none()
        .items_center()
        .gap_1()
        .rounded_full()
        .text_size(px(12.0))
        .cursor_pointer()
        .when(on, |pill| {
            pill.bg(rgb(palette.brand))
                .text_color(rgb(palette.on_brand))
                .hover(move |pill| pill.bg(rgb(palette.brand_hover)))
        })
        .when(!on, |pill| {
            pill.border_1()
                .border_color(rgb(palette.border))
                .text_color(rgb(palette.foreground))
                .hover(move |pill| pill.bg(rgb(palette.hover)))
        })
}

/// An icon pill that turns a filter on and off.
fn toggle_pill(
    key: &'static str,
    (glyph, tip): (Glyph, &'static str),
    on: bool,
    palette: Palette,
    cx: &mut Context<ChatFind>,
) -> AnyElement {
    let selector = if key == "attachment" {
        "chat-find-attachment"
    } else {
        "chat-find-mentions"
    };
    pill(selector, palette, on)
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tr(tip)).build(window, cx))
        .child(glyph.icon().size(px(14.0)))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if key == "attachment" {
                this.toggle_attachment(cx);
            } else {
                this.toggle_mentions(cx);
            }
        }))
        .into_any_element()
}

/// A chip's ×: the filter goes.
fn chip_remove(
    selector: &'static str,
    tip: &'static str,
    palette: Palette,
    cx: &mut Context<ChatFind>,
    remove: impl Fn(&mut ChatFind, &mut Context<ChatFind>) + 'static,
) -> AnyElement {
    div()
        .debug_selector(move || selector.to_owned())
        .id(selector)
        .flex_none()
        .rounded_full()
        .text_color(rgb(palette.on_brand))
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tr(tip)).build(window, cx))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            remove(this, cx);
        }))
        .child(Glyph::X.icon().size(px(12.0)))
        .into_any_element()
}

/// A row of a popup's menu; `check` keeps a column for a check, shown when it is chosen.
fn menu_row(selector: String, palette: Palette, check: Option<bool>) -> gpui::Stateful<gpui::Div> {
    div()
        .debug_selector({
            let selector = selector.clone();
            move || selector.clone()
        })
        .id(SharedString::from(selector))
        .h(px(32.0))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .text_size(px(14.0))
        .cursor_pointer()
        .hover(move |row| row.bg(rgb(palette.hover)))
        .when_some(check, |row, chosen| {
            row.child(
                div()
                    .size(px(16.0))
                    .flex_none()
                    .when(chosen, |mark| mark.child(Glyph::CHECK.icon().size(px(16.0)))),
            )
        })
}

/// One of the conversation's people in the From menu.
fn person_row(
    at: usize,
    person: &Person,
    chosen: Option<&str>,
    palette: Palette,
    cx: &mut Context<ChatFind>,
) -> AnyElement {
    let mri = person.mri.clone();
    menu_row(
        format!("chat-find-from-{at}"),
        palette,
        Some(chosen == Some(person.mri.as_str())),
    )
    .child(people::avatar(
        Some(&person.name),
        person.picture.as_ref(),
        Size::Size(px(24.0)),
    ))
    .child(div().min_w_0().truncate().child(person.listed()))
    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_sender(&mri, cx)))
    .into_any_element()
}

/// A state with no results: an icon in a tinted circle, a title and a line under it.
fn state(glyph: Option<Glyph>, title: &str, hint: &str, palette: Palette) -> AnyElement {
    let title = SharedString::from(tr(title).to_owned());
    let hint = SharedString::from(tr(hint).to_owned());
    div()
        .debug_selector(|| "chat-find-state".to_owned())
        .w_full()
        .px_6()
        .pt_16()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .text_center()
        .child(
            div()
                .size(px(96.0))
                .mb_2()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rgb(palette.selected))
                .text_color(rgb(palette.brand))
                .child(glyph.unwrap_or(Glyph::LOADING).icon().size(px(40.0))),
        )
        .child(
            div()
                .text_size(px(18.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.foreground))
                .child(title),
        )
        .when(!hint.is_empty(), |state| {
            state.child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.muted_foreground))
                    .child(hint),
            )
        })
        .into_any_element()
}

/// A row, with its month's header over it when it is the month's first.
fn grouped(header: Option<String>, row: AnyElement, palette: Palette) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .when_some(header, |group, header| {
            group.child(
                div()
                    .debug_selector(|| "chat-find-month".to_owned())
                    .px_4()
                    .pt_3()
                    .pb_1()
                    .text_size(px(12.0))
                    .text_color(rgb(palette.muted_foreground))
                    .child(header),
            )
        })
        .child(row)
        .into_any_element()
}

/// The month a time is in, as Teams heads it: "This month", else "October 2026".
#[must_use]
pub fn month_label<Tz: chrono::TimeZone>(ms: i64, now: &DateTime<Tz>) -> String {
    let Some(at) = now.timezone().timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    if (at.year(), at.month()) == (now.year(), now.month()) {
        tr("This month").to_owned()
    } else {
        let day = at.naive_local();
        day.format(&dates::localize("%B %Y", &day)).to_string()
    }
}

/// A day as a row shows it (`12/4`).
#[must_use]
pub fn short_day(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|at| at.format(tr("%-m/%-d")).to_string())
        .unwrap_or_default()
}

/// Who a row is from: "You", and in a channel whether it posted or replied.
fn sender_line(hit: &FindHit) -> (Option<Glyph>, SharedString) {
    let name = hit.hit.sender.clone();
    match hit.placed {
        Placed::Chat => (None, name),
        Placed::Posted => (Some(Glyph::MESSAGE), trf("{0} posted", &[&name]).into()),
        Placed::Replied => (Some(Glyph::REPLY), trf("{0} replied", &[&name]).into()),
    }
}

fn message_row(
    at: usize,
    hit: &FindHit,
    (picture, shown): (Option<&people::Picture>, Shown),
    palette: Palette,
) -> gpui::Stateful<gpui::Div> {
    let (glyph, sender) = sender_line(hit);
    let files = hit
        .files
        .iter()
        .enumerate()
        .map(|(index, name)| file_chip(at, index, name, palette));
    row(format!("chat-find-result-{at}"), shown, palette)
        .child(people::avatar(Some(&hit.hit.sender), picture, Size::Size(px(28.0))))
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
                        .gap_1()
                        .text_size(px(12.0))
                        .text_color(rgb(palette.muted_foreground))
                        .when_some(glyph, |line, glyph| line.child(glyph.icon().size(px(12.0))))
                        .child(div().flex_1().min_w_0().truncate().child(sender))
                        .child(div().flex_none().child(short_day(hit.hit.target.arrival_time))),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .text_color(rgb(palette.foreground))
                        .line_clamp(3)
                        .child(found_marked(&hit.hit.snippet, &hit.hit.matched)),
                )
                .children(files),
        )
}

/// A row of the results: highlighted while the list has the keyboard, a line under it.
fn row(selector: String, shown: Shown, palette: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .debug_selector({
            let selector = selector.clone();
            move || selector.clone()
        })
        .id(SharedString::from(selector))
        .w_full()
        .px_4()
        .py_2()
        .flex()
        .gap_3()
        .border_b_1()
        .border_color(rgb(palette.border))
        .cursor_pointer()
        .when(shown.highlighted, |row| row.bg(rgb(palette.selected)))
        .when(shown.highlighted && shown.focused, |row| {
            row.border_l_2().border_color(rgb(palette.brand))
        })
        .hover(move |row| row.bg(rgb(palette.hover)))
}

/// A file a message shares: its icon and name, in a bordered box.
fn file_chip(at: usize, index: usize, name: &SharedString, palette: Palette) -> AnyElement {
    let kind = FileKind::of(name.rsplit_once('.').map_or("", |(_, extension)| extension));
    div()
        .debug_selector(move || format!("chat-find-result-{at}-file-{index}"))
        .mt_1()
        .w(px(240.0))
        .h(px(32.0))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.surface))
        .child(crate::files::kind_icon(
            kind,
            16.0,
            format!("chat-find-result-{at}-file-{index}-icon"),
        ))
        .child(div().min_w_0().truncate().text_size(px(12.0)).child(name.clone()))
        .into_any_element()
}

fn file_row(
    at: usize,
    file: &FoundFile,
    marked: &[std::ops::Range<usize>],
    (highlighted, focused): (bool, bool),
    palette: Palette,
) -> gpui::Stateful<gpui::Div> {
    let kind = FileKind::of(
        file.kind
            .as_deref()
            .unwrap_or_else(|| file.name.rsplit_once('.').map_or("", |(_, e)| e)),
    );
    let by = [
        file.modified_by.clone(),
        file.modified_ms.map(short_day).filter(|day| !day.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    let shown = Shown { highlighted, focused };
    row(format!("chat-find-file-{at}"), shown, palette)
        .items_center()
        .child(crate::files::kind_icon(kind, 28.0, format!("chat-find-file-{at}-icon")))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.0))
                        .child(found_marked(&SharedString::from(file.name.clone()), marked)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(palette.muted_foreground))
                        .child(by),
                ),
        )
}

/// A text with its matched words marked as Teams' Find marks them (in either theme).
pub(crate) fn found_marked(text: &SharedString, matched: &[std::ops::Range<usize>]) -> StyledText {
    let mark = found_mark();
    StyledText::new(text.clone()).with_highlights(
        matched
            .iter()
            .filter(|range| {
                range.end <= text.len() && text.is_char_boundary(range.start) && text.is_char_boundary(range.end)
            })
            .map(|range| (range.clone(), mark)),
    )
}

/// Teams' mark on a word Find found, in the results and in the message opened.
#[must_use]
pub fn found_mark() -> HighlightStyle {
    HighlightStyle {
        background_color: Some(rgb(MARK).into()),
        color: Some(rgb(ON_MARK).into()),
        ..HighlightStyle::default()
    }
}
