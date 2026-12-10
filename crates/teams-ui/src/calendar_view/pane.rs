//! The calendar's left pane (its month, Add calendar, My calendars, People's calendars, Show all), its toolbar, the
//! month picker under the toolbar's dates and the notice of a control that can't act yet.

use chrono::{Datelike as _, Duration, NaiveDate};
use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};

use super::{CalendarView, PANE_WIDTH, Toggle, separator};
use crate::calendar::{self, Mode};
use crate::fit::Fit;
use crate::icons::{Glyph, icon_button, selected_by};
use crate::l10n::{Language, current, dates, plural, tr};
use crate::theme::Palette;

/// Below this toolbar width the labels drop in every language.
pub(super) const COMPACT_BELOW: gpui::Pixels = px(900.0);
/// The toolbar's levels, as its [`Fit`] counts them, in the order Teams' toolbar gives up its room: Filter goes into
/// "…" first, then the action labels drop, then the view switcher goes into "…", and last the date range.
pub(super) const FILTER_IN_MORE: usize = 1;
pub(super) const NO_LABELS: usize = 2;
pub(super) const VIEW_IN_MORE: usize = 3;
pub(super) const RANGE_IN_MORE: usize = 4;
/// The range's gap and chevron after its words.
const DATES_CHEVRON: gpui::Pixels = px(22.0);

impl CalendarView {
    /// The left pane: the title, the month, Add calendar, My calendars and Show all.
    pub(super) fn left_pane(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .debug_selector(|| "calendar-pane".to_owned())
            .w(px(PANE_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(palette.surface))
            .border_r_1()
            .border_color(rgb(palette.border))
            .child(
                div()
                    .h(px(56.0))
                    .px_5()
                    .flex()
                    .items_center()
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr("Calendar")),
            )
            .child(self.mini_month_view(palette, cx))
            .child(self.fold_line(palette, cx))
            .child(self.calendars_list(palette, cx))
    }

    /// The left pane's month: its header (fold, month, arrows), the weekday letters and the weeks.
    pub(super) fn mini_month_view(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let month = self.mini_month;
        let folded = self.toggles.on(Toggle::MiniFolded);
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .child(selected_by(
                "calendar-mini-fold",
                icon_button(
                    "calendar-mini-fold",
                    if folded {
                        Glyph::CHEVRON_RIGHT
                    } else {
                        Glyph::CHEVRON_DOWN
                    },
                    if folded {
                        "Show the month"
                    } else {
                        "Show this week only"
                    },
                )
                .small()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggles.flip(Toggle::MiniFolded);
                    cx.notify();
                })),
            ))
            .child(
                div()
                    .flex_1()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(month.format(&dates::localize("%B %Y", &month)).to_string()),
            )
            .child(selected_by(
                "calendar-mini-previous",
                icon_button("calendar-mini-previous", Glyph::ARROW_UP, "Previous month")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mini_month = calendar::add_months(this.mini_month, -1);
                        cx.notify();
                    })),
            ))
            .child(selected_by(
                "calendar-mini-next",
                icon_button("calendar-mini-next", Glyph::ARROW_DOWN, "Next month")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mini_month = calendar::add_months(this.mini_month, 1);
                        cx.notify();
                    })),
            ));
        div()
            .px_4()
            .pt_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(header)
            .child(self.month_grid(month, false, palette, cx))
    }

    /// A small month (the left pane's, or the toolbar's `picker`): the weekday letters and its weeks, the days shown
    /// marked, today circled; the pane's folded shows only the anchor's week. A day clicked shows its days (and closes
    /// the picker).
    pub(super) fn month_grid(
        &self,
        month: NaiveDate,
        picker: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let id = if picker { "calendar-picker" } else { "calendar-mini" };
        let folded = !picker && self.toggles.on(Toggle::MiniFolded);
        let today = calendar::now().date_naive();
        let span = self.span();
        let first = calendar::monday(month);
        let language = current();
        let letters = div()
            .flex()
            .children(calendar::WEEKDAY_LETTERS.iter().zip(0u32..).map(|(letter, day)| {
                div()
                    .flex_1()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .child(if language == Language::English {
                        *letter
                    } else {
                        dates::short_weekday(language, day)
                    })
            }));
        let weeks = (0..6i64)
            .map(|week| first + Duration::days(7 * week))
            .filter(|monday| !folded || calendar::monday(self.anchor) == *monday)
            .map(|monday| {
                let marked = self.mode != Mode::Month && span.contains(monday) && span.days >= 5;
                div()
                    .flex()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if marked { palette.brand } else { palette.surface }))
                    .when(marked, |row| row.bg(rgb(palette.selected)))
                    .children((0..7).map(|day| {
                        let date = monday + Duration::days(day);
                        self.mini_day(id, date, month, today, picker, palette, cx)
                    }))
            });
        div().flex().flex_col().gap_0p5().child(letters).children(weeks)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one day cell of a small month, drawn from the month's state"
    )]
    pub(super) fn mini_day(
        &self,
        id: &'static str,
        date: NaiveDate,
        month: NaiveDate,
        today: NaiveDate,
        picker: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let in_month = date.month() == month.month();
        let is_today = date == today;
        let chosen = self.mode == Mode::Day && self.span().contains(date);
        let selector = format!("{id}-{}", date.format("%Y-%m-%d"));
        let face = div()
            .size(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_sm()
            .text_color(rgb(if is_today {
                palette.on_brand
            } else if in_month {
                palette.foreground
            } else {
                palette.muted_foreground
            }))
            .when(is_today, |face| {
                face.bg(rgb(palette.brand)).font_weight(gpui::FontWeight::BOLD)
            })
            .when(chosen && !is_today, |face| face.bg(rgb(palette.selected)))
            .child(date.day().to_string());
        div()
            .debug_selector(move || selector.clone())
            .id(SharedString::from(format!(
                "{id}-{}",
                date.ordinal() + 1000 * date.year().unsigned_abs()
            )))
            .flex_1()
            .h(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded_md()
            .hover(move |cell| cell.bg(rgb(palette.hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if picker {
                    this.picker = None;
                }
                this.go_to(date, cx);
            }))
            .child(face)
            .into_any_element()
    }

    /// The line under the month, its chevron folding the month to the week.
    pub(super) fn fold_line(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let line = || div().flex_1().h(px(1.0)).bg(rgb(palette.border));
        div()
            .px_4()
            .py_1()
            .flex()
            .items_center()
            .gap_2()
            .child(line())
            .child(selected_by(
                "calendar-fold",
                icon_button(
                    "calendar-fold",
                    if self.toggles.on(Toggle::MiniFolded) {
                        Glyph::CHEVRON_DOWN
                    } else {
                        Glyph::CHEVRON_UP
                    },
                    if self.toggles.on(Toggle::MiniFolded) {
                        "Show the month"
                    } else {
                        "Show this week only"
                    },
                )
                .xsmall()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggles.flip(Toggle::MiniFolded);
                    cx.notify();
                })),
            ))
            .child(line())
    }

    /// Add calendar, My calendars with the account's calendar, Show all.
    pub(super) fn calendars_list(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let ticked = !self.toggles.on(Toggle::Hidden);
        let tick = move |selector: &'static str| calendar_tick(selector, ticked, palette);
        let toggle_tick = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
            this.toggles.flip(Toggle::Hidden);
            cx.notify();
        });
        let toggle_tick_too = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
            this.toggles.flip(Toggle::Hidden);
            cx.notify();
        });
        let row = |id: &'static str| calendar_row(id, palette);
        let add = row("calendar-add")
            .text_color(rgb(palette.brand))
            .child(Glyph::CALENDAR_ADD.icon().size(px(18.0)))
            .child(tr("Add calendar"))
            .on_click(cx.listener(|this, _, window, cx| this.open_add_calendar(window, cx)));
        let open = !self.toggles.on(Toggle::MineFolded);
        let group = div()
            .flex()
            .items_center()
            .gap_1()
            .child(selected_by(
                "calendar-mine-fold",
                icon_button(
                    "calendar-mine-fold",
                    if open {
                        Glyph::CHEVRON_DOWN
                    } else {
                        Glyph::CHEVRON_RIGHT
                    },
                    if open { "Hide my calendars" } else { "Show my calendars" },
                )
                .small()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggles.flip(Toggle::MineFolded);
                    cx.notify();
                })),
            ))
            .child(
                row("calendar-mine")
                    .flex_1()
                    .px_1()
                    .child(tick("calendar-mine-tick"))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(tr("My calendars")))
                    .on_click(toggle_tick),
            );
        let own = open.then(|| {
            row("calendar-own")
                .ml(px(30.0))
                .child(tick("calendar-own-tick"))
                .child(tr("Calendar"))
                .on_click(toggle_tick_too)
        });
        let others = (self.toggles.on(Toggle::ShowAll) && open).then(|| {
            div()
                .ml(px(30.0))
                .px_2()
                .py_1()
                .text_sm()
                .text_color(rgb(palette.muted_foreground))
                .child(tr("No other calendars"))
        });
        let people = self.people_group(palette, cx);
        div()
            .px_3()
            .pt_1()
            .flex()
            .flex_col()
            .gap_2()
            .child(add)
            .child(group)
            .children(own)
            .children(others)
            .children(people)
            .child(div().flex().child(self.show_all(palette, cx)))
    }

    /// Show all (or Show less) under the calendars.
    fn show_all(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .debug_selector(|| "calendar-show-all".to_owned())
            .id("calendar-show-all")
            .ml(px(36.0))
            .mt_2()
            .px_2()
            .py_1()
            .w_auto()
            .rounded_md()
            .cursor_pointer()
            .text_color(rgb(palette.brand))
            .hover(move |link| link.bg(rgb(palette.hover)))
            .child(tr(if self.toggles.on(Toggle::ShowAll) {
                "Show less"
            } else {
                "Show all"
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggles.flip(Toggle::ShowAll);
                cx.notify();
            }))
    }

    /// The toolbar over the grid.
    pub(super) fn toolbar(&self, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mode = self.mode;
        let level = self.toolbar_level();
        let compact = level >= NO_LABELS;
        let pane_tip = if self.pane_shown() {
            "Hide the calendar pane"
        } else {
            "Show the calendar pane"
        };
        let today = Button::new("calendar-today")
            .icon(Glyph::CALENDAR_TODAY.icon())
            .when(!compact, |button| button.label(tr("Today")))
            .tooltip(tr("Go to today"))
            .accessibility_label(tr("Go to today"))
            .ghost()
            .on_click(cx.listener(|this, _, _, cx| this.today(cx)));
        let (previous_tip, next_tip) = if mode == Mode::Day && self.days > 1 {
            let days = u64::from(self.days);
            (
                plural(days, "Go to previous {0} day", "Go to previous {0} days"),
                plural(days, "Go to next {0} day", "Go to next {0} days"),
            )
        } else {
            (
                tr(&format!("Go to previous {}", mode.unit())).to_owned(),
                tr(&format!("Go to next {}", mode.unit())).to_owned(),
            )
        };
        let previous = icon_button("calendar-previous", Glyph::CHEVRON_LEFT, previous_tip)
            .on_click(cx.listener(|this, _, _, cx| this.step(false, cx)));
        let next = icon_button("calendar-next", Glyph::CHEVRON_RIGHT, next_tip)
            .on_click(cx.listener(|this, _, _, cx| this.step(true, cx)));
        div()
            .debug_selector(|| "calendar-toolbar".to_owned())
            .relative()
            .w_full()
            .min_w_0()
            .h(px(56.0))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .gap_1()
            .border_b_1()
            .border_color(rgb(palette.border))
            .child(self.measure_toolbar(cx))
            .child(selected_by(
                "calendar-pane-toggle",
                icon_button("calendar-pane-toggle", Glyph::PANEL_LEFT, pane_tip)
                    .on_click(cx.listener(|this, _, _, cx| this.flip_pane(cx))),
            ))
            .child(separator(palette))
            .child(selected_by("calendar-today", today))
            .child(selected_by("calendar-previous", previous))
            .child(selected_by("calendar-next", next))
            .map(|bar| {
                if level < RANGE_IN_MORE {
                    bar.child(selected_by("calendar-dates", self.dates_button(cx)).flex_1().min_w_0())
                } else {
                    bar.child(div().flex_1())
                }
            })
            .when(level < VIEW_IN_MORE, |bar| bar.child(self.mode_switcher(cx)))
            .when(level < FILTER_IN_MORE, |bar| bar.child(self.filter_menu(palette, cx)))
            .child(self.more_menu(level, palette, cx))
            .child(separator(palette))
            .child(self.meet_now_button(palette, cx))
            .child(Self::new_button(palette, compact, cx))
    }

    /// The date range keeps its full tooltip while its face shrinks beside the action buttons.
    fn dates_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("calendar-dates")
            .ghost()
            .w_full()
            .tooltip(self.title())
            .accessibility_label(self.title())
            .child(
                div()
                    .relative()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(
                        div()
                            .debug_selector(|| "calendar-dates-text".to_owned())
                            .min_w_0()
                            .text_ellipsis()
                            .child(self.title()),
                    )
                    .child(Glyph::CHEVRON_DOWN.icon().size(px(14.0)).flex_none())
                    .child(self.measure_dates(cx)),
            )
            .on_click(cx.listener(|this, _, _, cx| this.flip_picker(cx)))
    }

    /// Teams drops the toolbar's action labels when its calendar grid becomes narrow, or when the labels leave no room
    /// for the whole date range (a longer language, a larger font).
    pub(super) fn compact_toolbar(&self) -> bool {
        self.toolbar_level() >= NO_LABELS
    }

    /// How much of the toolbar has gone into "…" or lost its labels.
    pub(super) fn toolbar_level(&self) -> usize {
        self.toolbar_fit.level(&self.fit_key())
    }

    /// All but the range that changes the toolbar's widths: the view's name and the Filter's mark.
    fn fit_key(&self) -> String {
        format!("{}|{}", self.mode.key(), self.hidden.any())
    }

    /// Records the date range's width, and what all but the range takes at the level the toolbar drew.
    fn measure_dates(&self, cx: &Context<Self>) -> AnyElement {
        Fit::measure_text(
            &self.toolbar_fit,
            (self.fit_key(), self.title()),
            DATES_CHEVRON,
            cx.entity().downgrade(),
        )
    }

    fn measure_toolbar(&self, cx: &Context<Self>) -> AnyElement {
        Fit::measure_bar(
            &self.toolbar_fit,
            (self.fit_key(), self.title()),
            cx.entity().downgrade(),
        )
    }

    /// The view switcher: its icon, the view's name and a menu of the views, as Teams' has it: Day (its 1–7 days in a
    /// submenu), Work week, Week, Month, and Split view.
    pub(super) fn mode_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let mode = self.mode;
        let days = self.days;
        let split = self.split();
        selected_by(
            "calendar-mode",
            Button::new("calendar-mode")
                .ghost()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Glyph::CALENDAR_DAYS.icon().size(px(16.0)))
                        .child(mode.label())
                        .child(Glyph::CHEVRON_DOWN.icon().size(px(14.0))),
                )
                .dropdown_menu(move |menu, window, cx| views_menu(menu, &view, (mode, days, split), window, cx)),
        )
        .into_any_element()
    }

    /// "…": what the toolbar has no room for (the date range, the view switcher, the Filter), then Refresh.
    pub(super) fn more_menu(&self, level: usize, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let (mode, days, split, hidden) = (self.mode, self.days, self.split(), self.hidden());
        let title = self.title();
        selected_by(
            "calendar-more",
            icon_button("calendar-more", Glyph::MORE, "More options").dropdown_menu(move |menu, window, cx| {
                let mut menu = menu.min_w(px(220.0));
                if level >= RANGE_IN_MORE {
                    menu = menu.item(dates_item(view.clone(), title.clone()));
                }
                if level >= VIEW_IN_MORE {
                    let views = view.clone();
                    menu = menu.submenu_with_icon(
                        Some(Glyph::CALENDAR_DAYS.icon()),
                        mode.label(),
                        window,
                        cx,
                        move |menu, window, cx| views_menu(menu, &views, (mode, days, split), window, cx),
                    );
                }
                if level >= FILTER_IN_MORE {
                    let filters = view.clone();
                    menu = menu
                        .submenu_with_icon(
                            Some(Glyph::LIST_FILTER.icon()),
                            tr("Filter"),
                            window,
                            cx,
                            move |menu, _, _| super::filter::filter_items(menu, &filters, hidden, palette),
                        )
                        .separator();
                }
                let refresh = view.clone();
                menu.item(
                    PopupMenuItem::element(|_, _| {
                        div()
                            .debug_selector(|| "calendar-refresh".to_owned())
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Glyph::REFRESH.icon().size(px(14.0)))
                            .child(tr("Refresh"))
                    })
                    .on_click(move |_, _, cx: &mut App| {
                        let _ = refresh.update(cx, |view, cx| view.read(true, cx));
                    }),
                )
            }),
        )
        .into_any_element()
    }

    /// Opens the month picker, or closes it.
    fn flip_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = match self.picker {
            Some(_) => None,
            None => Some(self.anchor.with_day(1).unwrap_or(self.anchor)),
        };
        cx.notify();
    }

    /// The split New: the brand button and its menu's chevron.
    pub(super) fn new_button(palette: Palette, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let part = |id: &'static str| {
            div()
                .debug_selector(move || id.to_owned())
                .id(id)
                .h(px(32.0))
                .flex()
                .items_center()
                .gap_2()
                // the split button lit as one: the brand colour running into the accent across both parts
                .bg(crate::theme::gradient(
                    palette.brand,
                    crate::theme::mix(palette.brand, palette.accent, 0.6),
                    90.0,
                ))
                .text_color(rgb(palette.on_brand))
                .cursor_pointer()
                .hover(move |part| part.bg(rgb(palette.brand_hover)))
        };
        div()
            .ml_2()
            .flex()
            .items_center()
            .gap(px(1.0))
            .child(
                part("calendar-new")
                    .px_3()
                    .rounded_l_md()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .role(gpui::Role::Button)
                    .aria_label(tr("New event"))
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(tr("New event")).build(window, cx))
                    .child(Glyph::CALENDAR_ADD.icon().size(px(16.0)))
                    .when(!compact, |button| button.child(tr("New event")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let slot = this.next_slot();
                        this.new_event(slot, false, cx);
                    })),
            )
            .child(Self::new_menu(palette, cx))
            .into_any_element()
    }

    /// The split New's menu: a new event, or a new Teams meeting.
    fn new_menu(palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        selected_by(
            "calendar-new-more",
            Button::new("calendar-new-more")
                .h(px(32.0))
                .px_2()
                .rounded_r_md()
                .bg(crate::theme::gradient(
                    crate::theme::mix(palette.brand, palette.accent, 0.6),
                    palette.accent,
                    90.0,
                ))
                .text_color(rgb(palette.on_brand))
                .tooltip(tr("More ways to schedule"))
                .child(Glyph::CHEVRON_DOWN.icon().size(px(14.0)))
                .dropdown_menu(move |menu, _, _| {
                    menu.min_w(px(200.0))
                        .item(new_item(
                            view.clone(),
                            "calendar-new-event",
                            Glyph::CALENDAR,
                            "Event",
                            false,
                        ))
                        .item(new_item(
                            view.clone(),
                            "calendar-new-meeting",
                            Glyph::VIDEO,
                            "Teams meeting",
                            true,
                        ))
                }),
        )
        .into_any_element()
    }

    /// What a control that can't act yet says, with its close.
    pub(super) fn notice_bar(&self, palette: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let notice = self.notice?;
        Some(
            div()
                .debug_selector(|| "calendar-notice".to_owned())
                .mx_3()
                .mt_2()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.surface))
                .child(Glyph::INFO.icon().size(px(16.0)).text_color(rgb(palette.brand)))
                .child(div().flex_1().text_sm().child(tr(notice)))
                .child(selected_by(
                    "calendar-notice-close",
                    icon_button("calendar-notice-close", Glyph::X, "Close")
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                )),
        )
    }

    /// The month picker under the toolbar's dates.
    pub(super) fn picker_view(&self, palette: Palette, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let month = self.picker?;
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(month.format(&dates::localize("%B %Y", &month)).to_string()),
            )
            .child(selected_by(
                "calendar-picker-previous",
                icon_button("calendar-picker-previous", Glyph::ARROW_UP, "Previous month")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.picker = this.picker.map(|month| calendar::add_months(month, -1));
                        cx.notify();
                    })),
            ))
            .child(selected_by(
                "calendar-picker-next",
                icon_button("calendar-picker-next", Glyph::ARROW_DOWN, "Next month")
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.picker = this.picker.map(|month| calendar::add_months(month, 1));
                        cx.notify();
                    })),
            ));
        Some(
            div()
                .debug_selector(|| "calendar-picker".to_owned())
                .id("calendar-picker")
                .occlude()
                .absolute()
                .top(px(52.0))
                .left(px(150.0))
                .w(px(280.0))
                .p_3()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.surface))
                .shadow_lg()
                .child(header)
                .child(self.month_grid(month, true, palette, cx)),
        )
    }
}

/// A calendar's tick box: brand-filled with a check while its events are shown.
pub(super) fn calendar_tick(selector: &'static str, ticked: bool, palette: Palette) -> gpui::Div {
    div()
        .debug_selector(move || selector.to_owned())
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .border_1()
        .border_color(rgb(if ticked {
            palette.brand
        } else {
            palette.muted_foreground
        }))
        .when(ticked, |tick| {
            tick.bg(rgb(palette.brand))
                .text_color(rgb(palette.on_brand))
                .child(Glyph::CHECK.icon().size(px(12.0)))
        })
}

/// A row of the calendars' list.
pub(super) fn calendar_row(id: &'static str, palette: Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .debug_selector(move || id.to_owned())
        .id(id)
        .h(px(36.0))
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .rounded_md()
        .cursor_pointer()
        .hover(move |row| row.bg(rgb(palette.hover)))
}

/// A row of New's menu: a new event, or a Teams meeting (`online`), at the next half hour.
fn new_item(
    view: gpui::WeakEntity<CalendarView>,
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    online: bool,
) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .debug_selector(move || id.to_owned())
            .flex()
            .items_center()
            .gap_2()
            .child(glyph.icon().size(px(14.0)))
            .child(tr(label))
    })
    .on_click(move |_, _, cx: &mut App| {
        let _ = view.update(cx, |view, cx| {
            let slot = view.next_slot();
            view.new_event(slot, online, cx);
        });
    })
}

/// The views: Day (its 1–7 days in a submenu), Work week, Week, Month, and Split view.
fn views_menu(
    menu: gpui_component::menu::PopupMenu,
    view: &gpui::WeakEntity<CalendarView>,
    (mode, days, split): (Mode, u8, bool),
    window: &mut gpui::Window,
    cx: &mut Context<gpui_component::menu::PopupMenu>,
) -> gpui_component::menu::PopupMenu {
    let days_view = view.clone();
    let menu = menu.min_w(px(200.0)).submenu_with_icon(
        Some(Glyph::CALENDAR.icon()),
        tr("Day"),
        window,
        cx,
        move |menu, _, _| days_menu(menu, &days_view, mode, days),
    );
    let menu = Mode::ALL
        .iter()
        .filter(|choice| **choice != Mode::Day)
        .fold(menu, |menu, choice| menu.item(mode_item(view.clone(), *choice, mode)));
    menu.separator().item(split_item(view.clone(), split))
}

/// "…"'s date range, when the toolbar has no room for it: chosen, the month picker.
fn dates_item(view: gpui::WeakEntity<CalendarView>, title: String) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .debug_selector(|| "calendar-more-dates".to_owned())
            .flex()
            .items_center()
            .gap_2()
            .child(Glyph::CALENDAR.icon().size(px(14.0)))
            .child(title.clone())
    })
    .on_click(move |_, _, cx: &mut App| {
        let _ = view.update(cx, CalendarView::flip_picker);
    })
}

/// Day's submenu: 1 to 7 days, the number Day view shows checked.
fn days_menu(
    menu: gpui_component::menu::PopupMenu,
    view: &gpui::WeakEntity<CalendarView>,
    mode: Mode,
    days: u8,
) -> gpui_component::menu::PopupMenu {
    (1..=7u8).fold(menu.min_w(px(140.0)), |menu, count| {
        let view = view.clone();
        let selector = format!("calendar-days-{count}");
        let label = plural(u64::from(count), "{0} day", "{0} days");
        menu.item(
            PopupMenuItem::element(move |_, _| {
                let selector = selector.clone();
                div().debug_selector(move || selector.clone()).child(label.clone())
            })
            .checked(mode == Mode::Day && count == days)
            .on_click(move |_, _, cx: &mut App| {
                let _ = view.update(cx, |view, cx| view.set_days(count, cx));
            }),
        )
    })
}

/// A view of the view menu (Work week, Week, Month), checked while shown.
fn mode_item(view: gpui::WeakEntity<CalendarView>, choice: Mode, mode: Mode) -> PopupMenuItem {
    let selector = format!("calendar-mode-{}", choice.key());
    PopupMenuItem::element(move |_, _| {
        let selector = selector.clone();
        div().debug_selector(move || selector.clone()).child(choice.label())
    })
    .checked(choice == mode)
    .on_click(move |_, _, cx: &mut App| {
        let _ = view.update(cx, |view, cx| view.set_mode(choice, cx));
    })
}

/// The view menu's Split view, checked while on.
fn split_item(view: gpui::WeakEntity<CalendarView>, split: bool) -> PopupMenuItem {
    PopupMenuItem::element(|_, _| {
        div()
            .debug_selector(|| "calendar-split".to_owned())
            .flex()
            .items_center()
            .gap_2()
            .child(Glyph::COLUMNS.icon().size(px(14.0)))
            .child(tr("Split view"))
    })
    .checked(split)
    .on_click(move |_, _, cx: &mut App| {
        let _ = view.update(cx, |view, cx| view.set_split(!split, cx));
    })
}
