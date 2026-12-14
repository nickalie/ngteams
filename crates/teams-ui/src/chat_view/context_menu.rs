//! A right click on a message opens its menu at the pointer, as Teams' context menu does: the quick reactions in a
//! row, the last of them "More reactions", then every action that the message offers in Teams' order, also the ones
//! that the hover bar shows. Reply (a post's "Reply in thread"), Edit, Copy text and Delete come first. After a
//! hairline come Mark as unread and Translation, then the rows of the apps and workflows. Neither Teams menu has
//! "Customize": it is this app's own row (the hover bar's items), so it stays in the bar's "More options" only.
//!
//! It is the menu of "More options" ([`ChatView::options_overlay`]): the same rows, keys, lists and actions. Only its
//! place and its first rows are different. It opens at the pointer and moves to the other side of the pointer when
//! it has no space, then stays in the window. Its open list goes beside it; only when neither side has space do the
//! two go in one row, and the menu moves. The keys go into it, so Up and Down move through its rows. A system
//! message opens nothing. A right click on a link, on selected text or on a file card opens the menu of that thing
//! instead (`crate::selection`, `crate::files`).

use gpui::{
    AnyElement, Bounds, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::tooltip::Tooltip;

use super::{BarItem, ChatView, MessageAction, QUICK_EMOJI, menu_entry};
use crate::l10n::tr;
use crate::reactions;
use crate::theme::Palette;

/// The side of a reaction's button in the menu's row, px.
const REACTION_BUTTON: f32 = 32.0;

/// The space between the menu and its open list, px.
const SIDE_GAP: f32 = 4.0;

/// A holder at the pointer `at`: its top left corner there, or on the other side when it has no space, in the window.
fn pointer_anchored(at: Point<Pixels>) -> gpui::Anchored {
    gpui::anchored()
        .attach(Bounds::new(at, gpui::size(px(0.0), px(0.0))), gpui::Anchor::BottomRight)
        .snap_to_window_with_margin(px(super::MENU_MARGIN))
}

/// The room across a window for an anchored holder: its width and its client inset (the shadow of client-side
/// decorations, which is not room).
#[derive(Clone, Copy)]
struct Room {
    viewport: Pixels,
    inset: Pixels,
}

impl Room {
    /// How far a holder from `left`, `width` wide, goes past the visible part of the window.
    fn overflow(self, left: Pixels, width: Pixels) -> Pixels {
        (self.inset - left).max(px(0.0)) + (left + width - (self.viewport - self.inset)).max(px(0.0))
    }

    /// The left edge that `gpui::anchored` gives a holder `width` wide attached `gap` away on the right of the span
    /// `target`: on its left when that goes less past the window, then snapped in with the menu's margin.
    fn attached_left(self, target: (Pixels, Pixels), width: Pixels, gap: Pixels) -> Pixels {
        let mut left = target.1 + gap;
        let overflow = self.overflow(left, width);
        let flipped = target.0 - gap - width;
        if overflow > px(0.0) && self.overflow(flipped, width) < overflow {
            left = flipped;
        }
        let margin = px(super::MENU_MARGIN) + self.inset;
        if left + width > self.viewport {
            left = self.viewport - width - margin;
        }
        if left < px(0.0) { margin } else { left }
    }
}

/// Whether a list goes beside a menu `width` wide that a right click at `at` opened, and does not cover it. It is
/// found from the pointer, not from where the menu was drawn, so the choice is stable.
fn list_fits_beside(at: Point<Pixels>, width: Pixels, room: Room) -> bool {
    let list = px(crate::workflow_run::menu::PANEL_WIDTH);
    let menu = room.attached_left((at.x, at.x), width, px(0.0));
    let left = room.attached_left((menu, menu + width), list, px(SIDE_GAP));
    left >= menu + width || left + list <= menu
}

impl ChatView {
    /// A right click at `at` on `message` (or on a post on its way: [`super::unsent_menu`]): its menu opens there, with
    /// the keys in it. A message that offers no action opens nothing.
    pub fn open_context_menu(&mut self, message: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let offered = self
            .message_items()
            .any(|item| item.id == message && !item.actions().is_empty());
        if !offered && !self.offers_unsent_menu(message) {
            return;
        }
        crate::selection::close_link_menu(cx);
        self.text_selection.close_menu();
        if self.bar_customize.is_some() {
            self.close_bar_customize(window, cx);
        }
        self.options = None;
        self.toggle_options(message, cx);
        self.options_pointer = Some(at);
        self.keys_into_menu(window, cx);
    }

    /// The menu that a right click opened, its top left corner at the pointer, and its open list (`side`) on its
    /// right, or on its left when the right has no space. Each has its own anchor, so the list does not move the menu.
    /// When the list fits on neither side, the menu and the list go in one row at the pointer that stays in the window,
    /// so the menu moves when the list opens; a window narrower than the row cuts the row's right end.
    pub(super) fn context_placed(
        &self,
        at: Point<Pixels>,
        menu: impl IntoElement,
        side: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = Room {
            viewport: window.viewport_size().width,
            inset: window.client_inset().unwrap_or_default(),
        };
        let holder = Self::menu_keys_on(div(), cx);
        let side = side.map(|list| div().relative().child(list).child(super::measured(&self.side_at)));
        let Some((list, menu_at)) = side.zip(self.menu_at.get()) else {
            self.side_at.set(None);
            return holder
                .child(pointer_anchored(at).child(div().pt_1().child(menu)))
                .into_any_element();
        };
        // gpui places the whole panel, its border too
        let panel = menu_at.dilate(px(super::MENU_BORDER));
        if !list_fits_beside(at, panel.size.width, room) {
            let row = div().pt_1().flex().items_start().gap_1().child(menu).child(list);
            return holder.child(pointer_anchored(at).child(row)).into_any_element();
        }
        let side = gpui::anchored()
            .attach(panel, gpui::Anchor::TopRight)
            .anchor(gpui::Anchor::TopLeft)
            .offset(gpui::point(px(SIDE_GAP), px(0.0)))
            .snap_to_window_with_margin(px(super::MENU_MARGIN))
            .child(list);
        holder
            .child(pointer_anchored(at).child(div().pt_1().child(menu)))
            .child(side)
            .into_any_element()
    }

    /// The first rows of the menu that a right click opened: the quick reactions, then the message's actions in
    /// Teams' order, then after a hairline Mark as unread and "Translation".
    pub(super) fn context_entries(
        &self,
        message: &str,
        actions: &[MessageAction],
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut entries = Vec::new();
        if actions.contains(&MessageAction::React) {
            entries.push(self.reaction_row(message, palette, cx));
        }
        let first: Vec<MessageAction> = [BarItem::Reply, BarItem::Edit, BarItem::Copy, BarItem::Delete]
            .into_iter()
            .filter_map(|item| super::bar_customize::bar_action(item, actions))
            .collect();
        if !entries.is_empty() && !first.is_empty() {
            entries.push(crate::workflow_run::menu::separator(palette));
        }
        entries.extend(
            first
                .into_iter()
                .map(|action| menu_entry(message, action, palette, window, cx)),
        );
        let unread = actions
            .contains(&MessageAction::MarkUnread)
            .then(|| menu_entry(message, MessageAction::MarkUnread, palette, window, cx));
        let translation = self.translation_entry(message, palette, cx);
        if (unread.is_some() || translation.is_some()) && !entries.is_empty() {
            entries.push(crate::workflow_run::menu::separator(palette));
        }
        entries.extend(unread);
        entries.extend(translation);
        entries
    }

    /// The menu's row of reactions: each quick reaction sets the account's own, or takes it back when it is set (then
    /// marked), and "More reactions" opens every reaction; each closes the menu.
    fn reaction_row(&self, message: &str, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mine = self.own_reaction_keys(message);
        let quick = self.quick.iter().map(|key| {
            let (message, toggled) = (message.to_owned(), key.clone());
            let face = reactions::emoji(key, px(QUICK_EMOJI)).into_any_element();
            let described = SharedString::from(reactions::description(key).to_owned());
            reaction_button(
                format!("menu-react-{key}"),
                (face, described),
                mine.contains(key),
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.options = None;
                    this.toggle_reaction(&message, &toggled, cx);
                }),
            )
        });
        let shown = message.to_owned();
        let more = reaction_button(
            "menu-react-more".to_owned(),
            (
                MessageAction::React.glyph().icon().size(px(18.0)).into_any_element(),
                tr("More reactions").into(),
            ),
            false,
            palette,
            cx.listener(move |this, _, window, cx| {
                this.act(MessageAction::React, &shown, window, cx);
                this.open_more(window, cx);
            }),
        );
        div()
            .debug_selector(|| "message-menu-reactions".to_owned())
            .flex()
            .items_center()
            .gap_0p5()
            .children(quick)
            .child(more)
            .into_any_element()
    }
}

/// A button of the menu's row of reactions: its face, its tooltip and its test selector `id`; a reaction of the
/// account's own is marked.
fn reaction_button(
    id: String,
    (face, described): (AnyElement, SharedString),
    mine: bool,
    palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let selector = id.clone();
    let button = div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(move || selector.clone())
        .size(px(REACTION_BUTTON))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .text_color(rgb(palette.foreground))
        .hover(move |style| style.bg(rgb(palette.hover)))
        .tooltip(move |window, cx| Tooltip::new(described.clone()).build(window, cx))
        .on_click(on_click)
        .child(face);
    let button = if mine { button.bg(rgb(palette.selected)) } else { button };
    crate::keyboard::stop(id, button, palette).into_any_element()
}

impl ChatView {
    /// What a right click on `item`'s bubble calls: its menu opens at the pointer. None on a message that offers no
    /// action.
    pub(super) fn context_opener(item: &super::MessageItem, cx: &mut Context<Self>) -> Option<super::OnRightClick> {
        if item.actions().is_empty() {
            return None;
        }
        let message = item.id.clone();
        Some(Box::new(cx.listener(
            move |this, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_context_menu(&message, event.position, window, cx);
            },
        )))
    }

    /// Where the open menu's panel was drawn last, in the window: none while no menu is open.
    #[must_use]
    pub fn message_menu_bounds(&self) -> Option<Bounds<Pixels>> {
        self.options.as_ref().and(self.menu_at.get())
    }

    /// Where the list beside the menu that a right click opened was drawn last, in the window: none while no list
    /// is open there.
    #[must_use]
    pub fn message_side_list_bounds(&self) -> Option<Bounds<Pixels>> {
        self.options_pointer
            .and(self.side_list.as_ref())
            .and(self.side_at.get())
    }

    /// Closes the message's menu and the list beside it, wherever they are open.
    pub fn close_message_menu(&mut self, cx: &mut Context<Self>) {
        if self.options.take().is_some() {
            self.side_list = None;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px};

    use super::{Room, list_fits_beside};

    const MENU: f32 = 200.0;

    fn fits(x: f32, viewport: f32, inset: f32) -> bool {
        let room = Room {
            viewport: px(viewport),
            inset: px(inset),
        };
        list_fits_beside(point(px(x), px(100.0)), px(MENU), room)
    }

    #[test]
    fn the_shadow_of_client_decorations_is_not_room_for_the_menu_or_its_list() {
        // the menu flips to the pointer's left, and the list on its left would snap over it
        assert!(!fits(436.0, 650.0, 20.0));
        assert!(fits(436.0, 650.0, 0.0));
    }

    #[test]
    fn the_menu_flips_only_when_it_goes_past_the_window_not_its_margin() {
        // the menu stays at 395 and the list fits on its left, at 131
        assert!(fits(395.0, 600.0, 0.0));
    }

    #[test]
    fn a_list_with_room_on_neither_side_does_not_fit() {
        assert!(!fits(250.0, 500.0, 0.0));
        assert!(fits(20.0, 800.0, 0.0));
    }
}
