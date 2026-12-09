//! The pieces the Teams notification page is drawn from, as Teams draws them: a section's title over its boxes, a box
//! with its icon and title on top, rows under the title, a checkbox row, a switch with "On" or "Off" before it, a
//! dropdown, and the picture tiles of the position and the size.

use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::menu::DropdownMenu as _;
use gpui_component::switch::Switch;
use gpui_component::{Disableable as _, Sizable as _};

use super::super::{Apply, MENU_HEIGHT, Pick, pick_item};
use crate::icons::{Glyph, selected_by};
use crate::l10n::{tr, tr_shared};
use crate::theme::{self, Palette};

/// How far a box's rows sit in from its edge, past its icon, px.
const INDENT: f32 = 36.0;
/// A dropdown's width, as Teams draws them, px.
const CHOICE_WIDTH: f32 = 250.0;
/// A tile's width, px.
const TILE_WIDTH: f32 = 170.0;
/// A tile's picture height, px.
const TILE_PICTURE: f32 = 80.0;

/// What a switch or a checkbox does with its new value.
pub(in crate::settings_view) type Toggle = Rc<dyn Fn(bool, &mut App)>;

/// A section: its title, then its boxes.
pub(super) fn section(title: &'static str, boxes: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .pl_2p5()
                .pt_2()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(tr(title)),
        )
        .children(boxes)
        .into_any_element()
}

/// A box of rows, its test selector `selector`.
pub(super) fn panel(selector: &'static str, rows: Vec<AnyElement>, palette: Palette) -> AnyElement {
    div()
        .debug_selector(move || selector.to_owned())
        .flex()
        .flex_col()
        .gap_1()
        .px_5()
        .py_3()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.surface))
        .children(rows)
        .into_any_element()
}

/// A box's top row: its icon, its title (and a line under it), and a control at its end.
pub(super) fn head(
    glyph: Glyph,
    title: &'static str,
    description: Option<&'static str>,
    control: Option<AnyElement>,
    palette: Palette,
) -> AnyElement {
    div()
        .min_h(px(44.0))
        .flex()
        .items_center()
        .gap_4()
        .child(
            div()
                .w(px(20.0))
                .flex_none()
                .flex()
                .justify_center()
                .child(glyph.icon().size(px(18.0)).text_color(rgb(palette.foreground))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(tr(title))
                .children(description.map(|description| {
                    div()
                        .text_sm()
                        .text_color(rgb(palette.muted_foreground))
                        .child(tr(description))
                })),
        )
        .children(control.map(|control| div().flex_none().child(control)))
        .into_any_element()
}

/// A row under a box's title: its words, and its control at its end.
pub(super) fn line(title: impl Into<SharedString>, control: impl IntoElement) -> AnyElement {
    div()
        .min_h(px(44.0))
        .pl(px(INDENT))
        .flex()
        .items_center()
        .gap_4()
        .child(div().flex_1().min_w_0().child(tr_shared(title.into())))
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// A row with a control alone at its start (a checkbox), and maybe more at its end.
pub(super) fn lead(start: impl IntoElement, end: Option<AnyElement>) -> AnyElement {
    div()
        .min_h(px(40.0))
        .pl(px(INDENT))
        .flex()
        .items_center()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(end.is_some(), |start| start.max_w(px(420.0)))
                .child(start),
        )
        .children(end.map(|end| div().flex_1().flex().justify_end().child(end)))
        .into_any_element()
}

/// A checkbox with its words, its test selector `id`.
pub(super) fn checkbox(id: &'static str, label: &'static str, checked: bool, enabled: bool, set: Toggle) -> AnyElement {
    selected_by(
        id,
        Checkbox::new(id)
            .large()
            .label(tr(label))
            .checked(checked)
            .disabled(!enabled)
            .on_click(move |checked: &bool, _, cx| set(*checked, cx)),
    )
    .into_any_element()
}

/// A switch with "On" or "Off" before it, as Teams draws it; its test selector `id`, the word's `<id>-on` or
/// `<id>-off`.
pub(in crate::settings_view) fn toggle(
    id: &'static str,
    on: bool,
    enabled: bool,
    set: Toggle,
    palette: Palette,
) -> AnyElement {
    let state = format!("{id}-{}", if on { "on" } else { "off" });
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .debug_selector(move || state.clone())
                .text_sm()
                .text_color(rgb(palette.foreground))
                .child(tr(if on { "On" } else { "Off" })),
        )
        .child(selected_by(
            id,
            Switch::new(id)
                .checked(on)
                .disabled(!enabled)
                .on_click(move |on: &bool, _, cx| set(*on, cx)),
        ))
        .into_any_element()
}

/// A dropdown of `picks` showing the one chosen; its test selector `group`, each of its rows' `<group>-<key>`.
pub(super) fn choice(group: &'static str, picks: Vec<Pick>, enabled: bool, palette: Palette) -> AnyElement {
    let shown = picks
        .iter()
        .find(|pick| pick.chosen)
        .map(|pick| pick.label.clone())
        .unwrap_or_default();
    let face = div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .min_w_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_left()
                .child(shown),
        )
        .child(
            Glyph::CHEVRON_DOWN
                .icon()
                .size(px(14.0))
                .text_color(rgb(palette.muted_foreground)),
        );
    let picks = Rc::new(picks);
    selected_by(
        group,
        Button::new(group)
            .outline()
            .w(px(CHOICE_WIDTH))
            .disabled(!enabled)
            .child(face)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = menu.min_w(px(CHOICE_WIDTH)).scrollable(true).max_h(px(MENU_HEIGHT));
                picks
                    .iter()
                    .fold(menu, |menu, pick| menu.item(pick_item(group, pick, palette)))
            }),
    )
    .into_any_element()
}

/// A button with its words, its test selector `id`.
pub(super) fn button(id: &'static str, label: &'static str, enabled: bool, press: Apply) -> AnyElement {
    selected_by(
        id,
        Button::new(id)
            .label(tr(label))
            .outline()
            .disabled(!enabled)
            .on_click(move |_, _, cx| press(cx)),
    )
    .into_any_element()
}

/// A tile of a visual choice: its picture, its name and a radio mark; its test selector `<group>-<key>`.
pub(super) fn tile(
    (group, key): (&'static str, &'static str),
    label: &'static str,
    picture: AnyElement,
    chosen: bool,
    choose: Apply,
    palette: Palette,
) -> AnyElement {
    let id: SharedString = format!("{group}-{key}").into();
    let selector = id.to_string();
    div()
        .debug_selector(move || selector.clone())
        .id(id)
        .w(px(TILE_WIDTH))
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(rgb(if chosen { palette.brand } else { palette.border }))
        .bg(rgb(palette.background))
        .cursor_pointer()
        .when(!chosen, |tile| {
            tile.hover(move |tile| tile.border_color(rgb(palette.muted_foreground)))
        })
        .child(picture)
        .child(
            div()
                .flex()
                .items_center()
                .text_sm()
                .child(div().flex_1().child(tr(label)))
                .child(radio(chosen, palette)),
        )
        .on_click(move |_, _, cx| choose(cx))
        .into_any_element()
}

/// A radio mark: a ring, filled in the brand colour when chosen.
fn radio(chosen: bool, palette: Palette) -> AnyElement {
    div()
        .size(px(16.0))
        .rounded_full()
        .border_1()
        .border_color(rgb(palette.brand))
        .flex()
        .items_center()
        .justify_center()
        .when(chosen, |ring| {
            ring.child(div().size(px(8.0)).rounded_full().bg(rgb(palette.brand)))
        })
        .into_any_element()
}

/// A tile's picture frame: a screen with its taskbar.
fn screen(palette: Palette) -> gpui::Div {
    div()
        .relative()
        .h(px(TILE_PICTURE))
        .w_full()
        .rounded_sm()
        .overflow_hidden()
        .bg(rgb(theme::mix(palette.background, palette.foreground, 0.06)))
}

/// The position tile's picture: a small notification in the screen's corner (`top`, `left`), in the brand colour when
/// chosen.
pub(super) fn corner_picture(top: bool, left: bool, chosen: bool, palette: Palette) -> AnyElement {
    let color = if chosen {
        palette.brand
    } else {
        theme::mix(palette.background, palette.foreground, 0.35)
    };
    let mark = div()
        .absolute()
        .w(px(50.0))
        .h(px(18.0))
        .rounded_sm()
        .bg(rgb(color))
        .flex()
        .items_center()
        .gap_1()
        .px_1()
        .child(div().size(px(7.0)).bg(rgb(palette.on_brand)))
        .child(div().flex_1().h(px(2.0)).bg(rgb(palette.on_brand)))
        .map(|mark| if top { mark.top(px(4.0)) } else { mark.bottom(px(14.0)) })
        .map(|mark| if left { mark.left(px(4.0)) } else { mark.right(px(4.0)) });
    let bar = div()
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(8.0))
        .bg(rgb(theme::mix(palette.background, palette.foreground, 0.18)));
    screen(palette).child(bar).child(mark).into_any_element()
}

/// The size tile's picture: a notification with a face and its lines, smaller when `compact`.
pub(super) fn size_picture(compact: bool, chosen: bool, palette: Palette) -> AnyElement {
    let (color, ink) = if chosen {
        (palette.brand, palette.on_brand)
    } else {
        (
            theme::mix(palette.background, palette.foreground, 0.35),
            palette.background,
        )
    };
    let bar = |width: f32| div().h(px(6.0)).w(px(width)).rounded_full().bg(rgb(ink));
    let lines = if compact {
        vec![bar(70.0), bar(40.0)]
    } else {
        vec![bar(70.0), bar(70.0), bar(40.0)]
    };
    let card = div()
        .w(px(116.0))
        .h(px(if compact { 34.0 } else { 52.0 }))
        .rounded_md()
        .bg(rgb(color))
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .child(div().size(px(22.0)).rounded_full().bg(rgb(ink)))
        .child(div().flex().flex_col().gap_1().children(lines));
    screen(palette)
        .flex()
        .items_center()
        .justify_center()
        .child(card)
        .into_any_element()
}
