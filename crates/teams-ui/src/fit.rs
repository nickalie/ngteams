//! A bar that gives up room step by step when it is narrow, or when its controls leave too little room for a text that
//! must show whole (a heading or a date range): each level is more compact than the one before it, and the caller
//! decides what a level drops (the action labels first, then more). Each bar measures itself while it draws, and draws
//! again once when its level changes. What it learned holds for one language and one font: a live switch of the
//! language, the font size or the font family measures again. Each level keeps the text's width in the style that level
//! draws it in, so a level that draws a smaller text neither goes back and forth with a larger one nor gives up room
//! too early; a new text is shaped again in each level's style, also at a level that does not show it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, IntoElement as _, Pixels, SharedString, Styled as _, TextStyle, WeakEntity, Window, px};

use crate::l10n::{Language, current};

/// What a box too narrow for its text showed at one level of one layout.
struct Crowded {
    /// The width all but the text takes.
    beside: Pixels,
    /// The text's style at that level, and what follows the text in its box.
    style: TextStyle,
    after: Pixels,
    /// The text's width with `after`.
    wants: Pixels,
}

/// The bar's width and, for each layout and level of the bar where the text did not fit, what it measured. The
/// caller's key names all that changes the width beside the text (a view's name, a mark on a button), not the text.
pub struct Fit {
    below: Pixels,
    /// The least level below `below`.
    floor: usize,
    /// The most compact level.
    last: usize,
    width: Cell<Pixels>,
    /// The level the bar drew in this frame.
    drawn: Cell<usize>,
    /// The text that `crowded` holds the widths of.
    text: RefCell<String>,
    crowded: RefCell<HashMap<(String, usize), Crowded>>,
    /// The language, the rem size and the font family that `crowded` was measured in.
    basis: RefCell<Option<(Language, Pixels, SharedString)>>,
}

impl Fit {
    /// A bar of two levels, which drops its labels below `below`.
    pub fn new(below: Pixels) -> Rc<Self> {
        Self::with_levels(below, 1, 1)
    }

    /// A bar whose most compact level is `last`; it is at level `floor` or more below `below`.
    pub fn with_levels(below: Pixels, floor: usize, last: usize) -> Rc<Self> {
        Rc::new(Self {
            below,
            floor,
            last,
            width: Cell::new(px(0.0)),
            drawn: Cell::new(0),
            text: RefCell::new(String::new()),
            crowded: RefCell::new(HashMap::new()),
            basis: RefCell::new(None),
        })
    }

    /// The level of the layout `key` names: the first whose controls leave room for the whole text. A level where the
    /// text has not been seen too narrow counts as one where it fits.
    pub fn level(&self, key: &str) -> usize {
        let width = self.width.get();
        let first = if width < self.below {
            self.floor.min(self.last)
        } else {
            0
        };
        let crowded = self.crowded.borrow();
        (first..self.last)
            .find(|level| {
                crowded
                    .get(&(key.to_owned(), *level))
                    .is_none_or(|seen| width >= seen.beside + seen.wants)
            })
            .unwrap_or(self.last)
    }

    /// Whether the bar drops its labels (any level but the first) in the layout `key` names.
    pub fn compact(&self, key: &str) -> bool {
        self.level(key) > 0
    }

    /// Measures the bar that shows `text` at some levels: put it first in the bar, which must be `relative`, so the
    /// text is measured against this frame's width.
    pub fn measure_bar<V: 'static>(fit: &Rc<Self>, (key, text): (String, String), view: WeakEntity<V>) -> AnyElement {
        let fit = Rc::clone(fit);
        overlay(move |width, window| {
            let drawn = fit.level(&key);
            fit.drawn.set(drawn);
            fit.width.set(width);
            let basis = Some((current(), window.rem_size(), window.text_style().font_family));
            if fit.basis.replace(basis.clone()) != basis {
                fit.crowded.borrow_mut().clear();
            }
            if *fit.text.borrow() != text {
                for seen in fit.crowded.borrow_mut().values_mut() {
                    seen.wants = shaped(window, &seen.style, &text) + seen.after;
                }
                fit.text.replace(text);
            }
            if drawn != fit.level(&key) {
                redraw(&view, window);
            }
        })
    }

    /// Measures the box that holds `text` (and `after` of other content), which must be `relative`: when the box is
    /// narrower than its content, the bar remembers, for the level it drew, what all but the text takes and the text's
    /// style.
    pub fn measure_text<V: 'static>(
        fit: &Rc<Self>,
        (key, text): (String, String),
        after: Pixels,
        view: WeakEntity<V>,
    ) -> AnyElement {
        let fit = Rc::clone(fit);
        overlay(move |room, window| {
            let style = window.text_style();
            let wants = shaped(window, &style, &text) + after;
            let before = fit.level(&key);
            // the layout rounds a box to whole pixels
            if wants - room > px(1.0) {
                let seen = Crowded {
                    beside: fit.width.get() - room,
                    style,
                    after,
                    wants,
                };
                fit.crowded.borrow_mut().insert((key.clone(), fit.drawn.get()), seen);
            }
            if before != fit.level(&key) {
                redraw(&view, window);
            }
        })
    }
}

/// The width of `text` on one line in `style`.
fn shaped(window: &Window, style: &TextStyle, text: &str) -> Pixels {
    let font_size = style.font_size.to_pixels(window.rem_size());
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_line(text.to_owned().into(), font_size, &[run], None)
        .width
}

/// An empty canvas over its parent that reports the parent's width as it is laid out.
pub(crate) fn overlay(measured: impl FnOnce(Pixels, &mut Window) + 'static) -> AnyElement {
    gpui::canvas(
        move |bounds, window, _| measured(bounds.size.width, window),
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

pub(crate) fn redraw<V: 'static>(view: &WeakEntity<V>, window: &mut Window) {
    let view = view.clone();
    window.on_next_frame(move |_, cx| {
        let _ = view.update(cx, |_, cx| cx.notify());
    });
}
