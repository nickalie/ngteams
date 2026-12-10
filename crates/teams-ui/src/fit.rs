//! A bar whose action buttons drop their labels when the bar is narrow, or when the labels leave too little room for
//! a text that must show whole (a heading or a date range in a longer language). Each bar measures itself while it
//! draws, and draws again once when its choice changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{AnyElement, IntoElement as _, Pixels, Styled as _, WeakEntity, Window, px};

/// The width of a bar, and the width it needs to show its labels beside the whole text it measured. The need holds
/// for one key: the caller names in it all that changes the widths in the bar (the text, a mark on a button).
pub struct Fit {
    width: Cell<Pixels>,
    below: Pixels,
    need: RefCell<Option<(String, Pixels)>>,
}

impl Fit {
    /// A bar that drops its labels below `below` in every language.
    pub fn new(below: Pixels) -> Rc<Self> {
        Rc::new(Self {
            width: Cell::new(px(0.0)),
            below,
            need: RefCell::new(None),
        })
    }

    /// Whether the bar drops its labels in the state `key` names.
    pub fn compact(&self, key: &str) -> bool {
        let width = self.width.get();
        width < self.below
            || self
                .need
                .borrow()
                .as_ref()
                .is_some_and(|(measured, need)| measured == key && width < *need)
    }

    /// Measures the bar: put it last in the bar, which must be `relative`.
    pub fn measure_bar<V: 'static>(fit: &Rc<Self>, key: String, view: WeakEntity<V>) -> AnyElement {
        let fit = Rc::clone(fit);
        overlay(move |width, window| {
            let before = fit.compact(&key);
            fit.width.set(width);
            if before != fit.compact(&key) {
                redraw(&view, window);
            }
        })
    }

    /// Measures the box that holds `text` (and `after` of other content), which must be `relative`: when the labels
    /// show and the box is narrower than its content, the bar remembers how much wider it must be.
    pub fn measure_text<V: 'static>(
        fit: &Rc<Self>,
        (key, text): (String, String),
        after: Pixels,
        view: WeakEntity<V>,
    ) -> AnyElement {
        let fit = Rc::clone(fit);
        overlay(move |width, window| {
            if fit.compact(&key) {
                return;
            }
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let run = style.to_run(text.len());
            let drawn = window
                .text_system()
                .shape_line(text.clone().into(), font_size, &[run], None)
                .width;
            let deficit = drawn + after - width;
            // the layout rounds a box to whole pixels
            if deficit > px(1.0) {
                let need = fit.width.get() + deficit;
                fit.need.replace(Some((key.clone(), need)));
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
