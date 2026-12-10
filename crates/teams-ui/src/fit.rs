//! A bar that gives up room step by step when it is narrow, or when its controls leave too little room for a text that
//! must show whole (a heading or a date range): each level is more compact than the one before it, and the caller
//! decides what a level drops (the action labels first, then more). Each bar measures itself while it draws, and draws
//! again once when its level changes. What it learned holds for one language and one font: a live switch of the
//! language, the font size or the font family measures again. The text is measured at one size at every level, so
//! that a level that draws it smaller does not make the bar go back and forth; a new text is measured again, also
//! when the level it was drawn at does not show it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, IntoElement as _, Pixels, SharedString, Styled as _, WeakEntity, Window, px};

use crate::l10n::{Language, current};

/// The bar's width and the text's, and, for each layout and level of the bar, the width all but the text takes. The
/// caller's key names all that changes that width (a view's name, a mark on a button), not the text.
pub struct Fit {
    below: Pixels,
    /// The least level below `below`.
    floor: usize,
    /// The most compact level.
    last: usize,
    width: Cell<Pixels>,
    /// The level the bar drew in this frame.
    drawn: Cell<usize>,
    /// The text as last measured, and its width with what follows it in its box.
    text: RefCell<Option<(String, Pixels)>>,
    beside: RefCell<HashMap<(String, usize), Pixels>>,
    /// The language, the rem size and the font family that `text` and `beside` were measured in.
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
            text: RefCell::new(None),
            beside: RefCell::new(HashMap::new()),
            basis: RefCell::new(None),
        })
    }

    /// The level of the layout `key` names: the first whose controls leave room for the whole text. A level not
    /// measured yet counts as one where the text fits.
    pub fn level(&self, key: &str) -> usize {
        let width = self.width.get();
        let first = if width < self.below {
            self.floor.min(self.last)
        } else {
            0
        };
        let text = self.text.borrow().as_ref().map(|(_, width)| *width);
        let beside = self.beside.borrow();
        (first..self.last)
            .find(|level| {
                beside
                    .get(&(key.to_owned(), *level))
                    .zip(text)
                    .is_none_or(|(beside, text)| width >= *beside + text)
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
                fit.text.replace(None);
                fit.beside.borrow_mut().clear();
            }
            if fit
                .text
                .borrow()
                .as_ref()
                .is_some_and(|(measured, _)| *measured != text)
            {
                fit.text.replace(None);
            }
            if drawn != fit.level(&key) {
                redraw(&view, window);
            }
        })
    }

    /// Measures the box that holds `text` (and `after` of other content), which must be `relative`, in the text's size
    /// at the bar's first level: when the box is narrower than its content, the bar remembers what all but the text
    /// takes at the level it drew.
    pub fn measure_text<V: 'static>(
        fit: &Rc<Self>,
        (key, text): (String, String),
        after: Pixels,
        view: WeakEntity<V>,
    ) -> AnyElement {
        let fit = Rc::clone(fit);
        overlay(move |room, window| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let run = style.to_run(text.len());
            let wants = window
                .text_system()
                .shape_line(text.clone().into(), font_size, &[run], None)
                .width
                + after;
            let before = fit.level(&key);
            fit.text.replace(Some((text.clone(), wants)));
            // the layout rounds a box to whole pixels
            if wants - room > px(1.0) {
                fit.beside
                    .borrow_mut()
                    .insert((key.clone(), fit.drawn.get()), fit.width.get() - room);
            }
            if before != fit.level(&key) {
                redraw(&view, window);
            }
        })
    }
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
