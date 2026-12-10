//! A bar whose action buttons drop their labels when the bar is narrow, or, in a translation, when the labels leave
//! too little room for a text that must show whole (a heading or a date range in longer words). Each bar measures
//! itself while it draws, and draws again once when its choice changes. What it learned holds for one language and
//! one font: a live switch of the language, the font size or the font family measures again.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, IntoElement as _, Pixels, SharedString, Styled as _, WeakEntity, Window, div, px};

use crate::l10n::{Language, current, translated};

/// The bar's width and the text's, and, for each layout of the bar, the width all but the text takes while the
/// labels show. The caller's key names all that changes that width (a view's name, a mark on a button), not the text.
pub struct Fit {
    below: Pixels,
    width: Cell<Pixels>,
    /// The bar drew without its labels in this frame.
    drawn_compact: Cell<bool>,
    /// The text's width as last measured, with what follows it in its box.
    text: Cell<Option<Pixels>>,
    beside: RefCell<HashMap<String, Pixels>>,
    /// The language, the rem size and the font family that `text` and `beside` were measured in.
    basis: RefCell<Option<(Language, Pixels, SharedString)>>,
}

impl Fit {
    /// A bar that drops its labels below `below` in every language.
    pub fn new(below: Pixels) -> Rc<Self> {
        Rc::new(Self {
            below,
            width: Cell::new(px(0.0)),
            drawn_compact: Cell::new(false),
            text: Cell::new(None),
            beside: RefCell::new(HashMap::new()),
            basis: RefCell::new(None),
        })
    }

    /// Whether the bar drops its labels in the layout `key` names. A text not measured yet counts as wide as the last
    /// in this language and font, and as a text that fits before the first.
    pub fn compact(&self, key: &str) -> bool {
        let width = self.width.get();
        width < self.below
            || self
                .beside
                .borrow()
                .get(key)
                .zip(self.text.get())
                .is_some_and(|(beside, text)| width < *beside + text)
    }

    /// Measures the bar: put it first in the bar, which must be `relative`, so the text is measured against this
    /// frame's width.
    pub fn measure_bar<V: 'static>(fit: &Rc<Self>, key: String, view: WeakEntity<V>) -> AnyElement {
        let fit = Rc::clone(fit);
        overlay(move |width, window| {
            let drawn = fit.compact(&key);
            fit.drawn_compact.set(drawn);
            fit.width.set(width);
            let basis = Some((current(), window.rem_size(), window.text_style().font_family));
            if fit.basis.replace(basis.clone()) != basis {
                fit.text.set(None);
                fit.beside.borrow_mut().clear();
            }
            if drawn != fit.compact(&key) {
                redraw(&view, window);
            }
        })
    }

    /// Measures the box that holds `text` (and `after` of other content), which must be `relative`: when the labels
    /// show and the box is narrower than its content, the bar remembers what all but the text takes. English keeps its
    /// layout: there the text never drops the labels.
    pub fn measure_text<V: 'static>(
        fit: &Rc<Self>,
        (key, text): (String, String),
        after: Pixels,
        view: WeakEntity<V>,
    ) -> AnyElement {
        if !translated() {
            return div().absolute().into_any_element();
        }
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
            let before = fit.compact(&key);
            fit.text.set(Some(wants));
            // the layout rounds a box to whole pixels
            if !fit.drawn_compact.get() && wants - room > px(1.0) {
                fit.beside.borrow_mut().insert(key.clone(), fit.width.get() - room);
            }
            if before != fit.compact(&key) {
                redraw(&view, window);
            }
        })
    }
}

/// An empty canvas over its parent that reports the parent's width as it is laid out.
fn overlay(measured: impl FnOnce(Pixels, &mut Window) + 'static) -> AnyElement {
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

fn redraw<V: 'static>(view: &WeakEntity<V>, window: &mut Window) {
    let view = view.clone();
    window.on_next_frame(move |_, cx| {
        let _ = view.update(cx, |_, cx| cx.notify());
    });
}
