//! Selecting a message's text with the mouse and copying it, as Teams allows: drag over the text (across its runs,
//! lines and blocks, and on into the messages above or below), double-click a word, triple-click a paragraph (a line
//! of code), Shift+click to extend; Ctrl+C or the right-click menu's "Copy" puts it on the clipboard.
//!
//! - **One selection per view** ([`TextSelection`]): a chat's or a channel's. Its ends are [`Spot`]s, a place in one
//!   unit of text: the message ([`MessageKey`], ordered as the view shows its messages), the unit's path among the
//!   message's blocks (as `rich_text` draws them, a paragraph's or a line of code's) and a byte offset in the unit's
//!   drawn text. Everything between the two ends, in that order, is selected.
//! - **One selection in the app**, as a page has one: a press that starts a selection in one view lets the selected
//!   text of every other view go (a channel's posts and its thread's replies, side by side).
//! - **Whole messages on mouse-up**, as Teams does: when the left button goes up on a selection over several messages,
//!   it takes each of them whole, at most [`MAX_WHOLE_MESSAGES`] of them from the one the press was in (the view hands
//!   its messages' order, [`TextSelection::set_messages`]). A selection inside one message stays as dragged.
//! - **Drawn by our own text element** ([`SelectableText`]): the unit's styled text (`rich_text`'s highlights) with
//!   the selected range on Teams' selection colour ([`colour`]), an I-beam over text and a pointing hand over a link.
//!   A press on it starts or extends the selection, a drag extends it into the unit level with the pointer that is
//!   nearest to it across (one of a table's cells, a card's columns or facts),
//!   and a click that selected nothing on a link opens the link (through `open_url`, only an `http`, `https` or
//!   `mailto` one). The view clears the selection on a press anywhere else in it.
//! - **Copied from the model, not the screen** ([`TextSelection::copied`]): the view hands every message it holds,
//!   and the copy is read from their laid-out blocks (`rich_text::units`), an emoticon as its emoji, as plain text and
//!   HTML (`crate::message_copy`). A selection inside one message copies the selected text, a unit a line; one over
//!   several messages copies each whole after its sender and time, as Teams does. So a selection reaching a message
//!   scrolled out of the list still copies whole.
//! - **The right-click menu** ([`menu`]): a right-click on selected text opens "Copy" with its key, as Teams' own menu over
//!   selected text; a right-click elsewhere goes on to the message under it.
//! - **A link's right-click menu** ([`open_link_menu`]): a right-click on a link opens, at the pointer, "Open link"
//!   (as a click opens it, only an `http`, `https` or `mailto` one) and "Copy link" (its `href` on the clipboard, not
//!   the text shown), in Teams' order, whether or not the text is selectable (a card's text too). One is open at a
//!   time, app-wide; the unit it was opened on draws it, over everything, and a press outside it or a choice closes it.
//! - Either right-click is the text's own: the message's menu under it does not open (`crate::chat_view`).

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClipboardItem, CursorStyle, DispatchPhase, Div, Element, ElementId,
    Global, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId, InteractiveElement as _,
    IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels,
    Point, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, StyledText, TextLayout, Window,
    WindowId, anchored, deferred, div, point, px, rgb,
};
use gpui_component::kbd::Kbd;

use crate::icons::Glyph;
use crate::message_copy;
use crate::picture_viewer::OpenPicture;
use crate::rich_text::{self, LinkRange, Rendered};
use crate::theme::Palette;

/// The right-click menu's entry.
pub const COPY: &str = "Copy";

/// A link's right-click menu's entry that puts the link on the clipboard.
pub const COPY_LINK: &str = "Copy link";

/// A link's right-click menu's entry that opens the link.
pub const OPEN_LINK: &str = "Open link";

/// How strongly the brand colour tints selected text's background (readable on every theme's bubbles, a selected
/// bubble's too).
const SELECTION_ALPHA: f32 = 0.35;

/// The right-click menu's width, px.
const MENU_WIDTH: f32 = 160.0;

/// The most messages a selection takes whole on mouse-up (Teams' limit).
pub const MAX_WHOLE_MESSAGES: usize = 30;

/// A post's subject's path in its message: before every block of its text.
pub const SUBJECT_PATH: [usize; 0] = [];

/// Where a message's cards' texts start in its paths: after every block of its text, before [`Spot::end_of`].
pub const CARDS_PATH: usize = usize::MAX - 1;

/// Selected text's background: the brand colour, tinted.
#[must_use]
pub fn colour(palette: Palette) -> Hsla {
    rich_text::tint(palette.brand, SELECTION_ALPHA)
}

/// Where a message stands among a view's messages: ordered as the view shows them (`order`, then its id).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MessageKey {
    pub order: (i64, i64),
    pub id: SharedString,
}

impl MessageKey {
    #[must_use]
    pub fn new(order: (i64, i64), id: impl Into<SharedString>) -> Self {
        Self { order, id: id.into() }
    }
}

/// A place in a message's text: its message, the unit's path among the message's blocks, and a byte offset in the
/// unit's drawn text. Ordered as read.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Spot {
    pub message: MessageKey,
    pub path: Vec<usize>,
    pub offset: usize,
}

impl Spot {
    /// Before every unit of `message`.
    #[must_use]
    pub fn start_of(message: MessageKey) -> Self {
        Self {
            message,
            path: Vec::new(),
            offset: 0,
        }
    }

    /// After every unit of `message`.
    #[must_use]
    pub fn end_of(message: MessageKey) -> Self {
        Self {
            message,
            path: vec![usize::MAX],
            offset: 0,
        }
    }
}

/// How a drag extends the selection: by character, by word (after a double-click) or by unit (after a triple-click).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Granularity {
    Char,
    Word,
    Unit,
}

#[derive(Debug, Default)]
struct State {
    anchor: Option<Spot>,
    head: Option<Spot>,
    /// While the left button drags: how it extends, and the range the press selected.
    drag: Option<(Granularity, Spot, Spot)>,
    /// Where the right-click menu is open, in the window.
    menu: Option<Point<Pixels>>,
    /// The view's messages, in order ([`TextSelection::set_messages`]).
    messages: Vec<MessageKey>,
    /// The pointer's last place in a drag, and how far across from it the text that took it is.
    nearest: Option<(Point<Pixels>, Pixels)>,
}

impl State {
    /// Lets the selection go, the right-click menu and a drag with it.
    fn clear(&mut self) -> bool {
        let had = self.anchor.is_some() || self.menu.is_some();
        self.anchor = None;
        self.head = None;
        self.drag = None;
        self.menu = None;
        had
    }

    /// Teams' mouse-up: a selection over several messages takes each whole, at most [`MAX_WHOLE_MESSAGES`] from the
    /// anchor's message. Whether it changed.
    fn take_whole_messages(&mut self) -> bool {
        let (Some(anchor), Some(head)) = (self.anchor.clone(), self.head.clone()) else {
            return false;
        };
        if anchor.message == head.message {
            return false;
        }
        let forward = anchor < head;
        let far = match (
            self.messages.binary_search(&anchor.message),
            self.messages.binary_search(&head.message),
        ) {
            (Ok(from), Ok(to)) if from.abs_diff(to) >= MAX_WHOLE_MESSAGES => {
                let last = if forward {
                    from + (MAX_WHOLE_MESSAGES - 1)
                } else {
                    from - (MAX_WHOLE_MESSAGES - 1)
                };
                self.messages[last].clone()
            }
            _ => head.message,
        };
        let (anchor, head) = if forward {
            (Spot::start_of(anchor.message), Spot::end_of(far))
        } else {
            (Spot::end_of(anchor.message), Spot::start_of(far))
        };
        let changed = self.anchor.as_ref() != Some(&anchor) || self.head.as_ref() != Some(&head);
        self.anchor = Some(anchor);
        self.head = Some(head);
        changed
    }
}

/// A view's text selection (see the module docs). Cloned, it is the same selection.
#[derive(Clone, Debug, Default)]
pub struct TextSelection(Rc<RefCell<State>>);

impl TextSelection {
    /// The selected range, in reading order, when it holds anything.
    #[must_use]
    pub fn range(&self) -> Option<(Spot, Spot)> {
        let state = self.0.borrow();
        let (anchor, head) = (state.anchor.clone()?, state.head.clone()?);
        match anchor.cmp(&head) {
            std::cmp::Ordering::Less => Some((anchor, head)),
            std::cmp::Ordering::Greater => Some((head, anchor)),
            std::cmp::Ordering::Equal => None,
        }
    }

    /// Whether nothing is selected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.range().is_none()
    }

    /// Whether the character that starts at `spot` is selected.
    #[must_use]
    pub fn contains(&self, spot: &Spot) -> bool {
        self.range().is_some_and(|(start, end)| (&start..&end).contains(&spot))
    }

    /// Whether all of `message` is selected: a row with no selectable text (a card, a system line, a deleted message)
    /// draws its words as selected then, as a page's selection over it shows them.
    #[must_use]
    pub fn covers(&self, message: &MessageKey) -> bool {
        self.range().is_some_and(|(start, end)| {
            start <= Spot::start_of(message.clone()) && Spot::end_of(message.clone()) <= end
        })
    }

    /// Whether it reaches over more than one message: its copy then gives each message whole ([`Self::copied`]).
    #[must_use]
    pub fn takes_whole(&self) -> bool {
        self.range().is_some_and(|(start, end)| start.message != end.message)
    }

    /// Selects from `anchor` to `head`.
    pub fn select(&self, anchor: Spot, head: Spot) {
        let mut state = self.0.borrow_mut();
        state.anchor = Some(anchor);
        state.head = Some(head);
        state.drag = None;
    }

    /// Selects nothing (and closes the menu); whether anything was selected or open.
    #[must_use]
    pub fn clear(&self) -> bool {
        self.0.borrow_mut().clear()
    }

    /// The view's messages (and messages on their way), in the order it shows them: what a selection taken whole on
    /// mouse-up counts its [`MAX_WHOLE_MESSAGES`] in.
    pub fn set_messages(&self, mut messages: Vec<MessageKey>) {
        messages.sort();
        self.0.borrow_mut().messages = messages;
    }

    /// Makes this the app's one selection: the one another view held lets its text go. Whether there was one.
    pub fn activate(&self, cx: &mut App) -> bool {
        let previous = cx.default_global::<Active>().0.replace(Rc::downgrade(&self.0));
        previous
            .and_then(|previous| previous.upgrade())
            .filter(|previous| !Rc::ptr_eq(previous, &self.0))
            .is_some_and(|previous| previous.borrow_mut().clear())
    }

    /// Where the right-click menu is open, while it is and something is selected.
    #[must_use]
    pub fn menu(&self) -> Option<Point<Pixels>> {
        let at = self.0.borrow().menu?;
        (!self.is_empty()).then_some(at)
    }

    /// Closes the right-click menu.
    pub fn close_menu(&self) {
        self.0.borrow_mut().menu = None;
    }

    /// The selected part of a unit of `len` bytes at `path` in `message`, when any of it is selected.
    #[must_use]
    pub fn range_in(&self, message: &MessageKey, path: &[usize], len: usize) -> Option<Range<usize>> {
        let (start, end) = self.range()?;
        let unit = (message, path);
        if unit < (&start.message, start.path.as_slice()) || unit > (&end.message, end.path.as_slice()) {
            return None;
        }
        let from = if unit == (&start.message, start.path.as_slice()) {
            start.offset.min(len)
        } else {
            0
        };
        let to = if unit == (&end.message, end.path.as_slice()) {
            end.offset.min(len)
        } else {
            len
        };
        (from < to).then_some(from..to)
    }

    /// The copy of the selection ([`crate::message_copy`]) from `messages` (every message the view holds, each with
    /// what a whole copy of it says, in any order): the selected text alone when it is inside one message, else
    /// each message from the first to the last whole. `None` when nothing is selected.
    pub fn copied<'r>(
        &self,
        messages: impl IntoIterator<Item = (MessageKey, message_copy::WholeMessage<'r>)>,
    ) -> Option<message_copy::Copied> {
        let (start, end) = self.range()?;
        let mut messages: Vec<(MessageKey, message_copy::WholeMessage<'r>)> = messages
            .into_iter()
            .filter(|(key, _)| *key >= start.message && *key <= end.message)
            .collect();
        messages.sort_by(|a, b| a.0.cmp(&b.0));
        if self.takes_whole() {
            let whole: Vec<_> = messages.into_iter().map(|(_, message)| message).collect();
            return message_copy::whole(&whole);
        }
        let (_, message) = messages.into_iter().next()?;
        let mut lines = Vec::new();
        let mut html = String::new();
        if let Some(subject) = &message.subject
            && let Some(range) = self.range_in(&start.message, &SUBJECT_PATH, subject.len())
        {
            let range = subject.floor_char_boundary(range.start)..subject.floor_char_boundary(range.end);
            let part = subject.get(range).unwrap_or_default();
            lines.push(part.to_owned());
            message_copy::subject_html(&mut html, part);
        }
        let cards = message
            .card_texts
            .iter()
            .map(|card| (card.path.as_slice(), card.text.as_ref()));
        for (within, rendered) in message.rendered.map(|text| (&[][..], text)).into_iter().chain(cards) {
            let units = self.selected_units(&(start.clone(), end.clone()), within, rendered);
            lines.extend(units.iter().map(|(unit, range)| unit.copied(range.clone())));
            html.push_str(&message_copy::shapes_html(&rich_text::shapes(rendered), &|unit| {
                units
                    .iter()
                    .filter(|(selected, _)| selected.path == unit.path)
                    .map(|(selected, range)| selected.copied_html(range.clone()))
                    .collect()
            }));
        }
        (!lines.is_empty()).then(|| message_copy::Copied {
            plain: lines.join("\n"),
            html: message_copy::wrapped(&html),
        })
    }

    /// The selected units of a text of one message, between `ends`, each with its selected range; `within` is the
    /// text's own path in the message ([`Scope::within`]).
    fn selected_units<'r>(
        &self,
        ends: &(Spot, Spot),
        within: &[usize],
        rendered: &'r Rendered,
    ) -> Vec<(rich_text::Unit<'r>, Range<usize>)> {
        let (start, end) = ends;
        let key = &start.message;
        rich_text::units(rendered)
            .into_iter()
            .filter_map(|unit| {
                let path = [within, &unit.path].concat();
                let here = (key, path.as_slice());
                // an empty unit inside the selection (a blank line) keeps its line
                let blank = unit.is_empty()
                    && here > (&start.message, start.path.as_slice())
                    && here < (&end.message, end.path.as_slice());
                let range = self.range_in(key, &path, unit.len()).or(blank.then_some(0..0))?;
                Some((unit, range))
            })
            .collect()
    }

    /// A press at `spot` in a unit whose drawn text is `text`: a single click starts a selection there (or, with
    /// Shift, extends the one there is), a double-click selects the word, a triple-click the unit.
    fn press(&self, spot: Spot, text: &str, click_count: usize, shift: bool) {
        let mut state = self.0.borrow_mut();
        state.menu = None;
        let (granularity, from, to) = match click_count {
            0 | 1 => (Granularity::Char, spot.clone(), spot.clone()),
            2 => {
                let word = word_at(text, spot.offset);
                (Granularity::Word, at(&spot, word.start), at(&spot, word.end))
            }
            _ => (Granularity::Unit, at(&spot, 0), at(&spot, text.len())),
        };
        if shift && click_count <= 1 && state.anchor.is_some() {
            let anchor = state.anchor.clone().unwrap_or_else(|| spot.clone());
            state.head = Some(spot);
            state.drag = Some((Granularity::Char, anchor.clone(), anchor));
            return;
        }
        state.anchor = Some(from.clone());
        state.head = Some(to.clone());
        state.drag = Some((granularity, from, to));
    }

    /// The pointer dragged to `spot` in a unit whose drawn text is `text`: the selection's moving end follows it, by
    /// the press's granularity. Whether the selection changed.
    fn drag_to(&self, spot: Spot, text: &str) -> bool {
        let mut state = self.0.borrow_mut();
        let Some((granularity, from, to)) = state.drag.clone() else {
            return false;
        };
        let (start, end) = match granularity {
            Granularity::Char => (spot.clone(), spot),
            Granularity::Word => {
                let word = word_at(text, spot.offset);
                (at(&spot, word.start), at(&spot, word.end))
            }
            Granularity::Unit => (at(&spot, 0), at(&spot, text.len())),
        };
        let (anchor, head) = if start < from { (to, start) } else { (from, end) };
        let changed = state.anchor.as_ref() != Some(&anchor) || state.head.as_ref() != Some(&head);
        state.anchor = Some(anchor);
        state.head = Some(head);
        changed
    }

    /// [`Self::activate`], and every window redrawn when another view's selection went.
    pub fn make_active(&self, cx: &mut App) {
        if self.activate(cx) {
            cx.refresh_windows();
        }
    }

    /// The left button went up: the drag is over, and a selection over several messages takes them whole. Whether
    /// the selection changed.
    fn release(&self) -> bool {
        let mut state = self.0.borrow_mut();
        state.nearest = None;
        state.drag.take().is_some() && state.take_whole_messages()
    }

    /// Whether the drag's pointer, at `position`, can go to the text `away` from it across: true when that text is
    /// as near as each text asked before at `position` (a table's cells, a card's facts). The last text to get true
    /// sets the selection's end, so the nearest text gets the drag.
    fn takes_drag(&self, position: Point<Pixels>, away: Pixels) -> bool {
        let mut state = self.0.borrow_mut();
        if state.drag.is_none() {
            return false;
        }
        let nearer = state.nearest.is_none_or(|(at, least)| at != position || away <= least);
        if nearer {
            state.nearest = Some((position, away));
        }
        nearer
    }

    /// Opens the right-click menu at `position` in the window (shown while something is selected).
    pub fn open_menu(&self, position: Point<Pixels>) {
        self.0.borrow_mut().menu = Some(position);
    }
}

/// The selection of the app's one view whose text is selected ([`TextSelection::activate`]).
#[derive(Default)]
struct Active(Option<std::rc::Weak<RefCell<State>>>);

impl Global for Active {}

/// `spot`'s unit at `offset`.
fn at(spot: &Spot, offset: usize) -> Spot {
    Spot { offset, ..spot.clone() }
}

/// What a character is, for a word's ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Other,
}

fn class(c: char) -> CharClass {
    if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Other
    }
}

/// The word around `offset` in `text`, as a double-click selects it: a run of letters and digits, a run of spaces, or
/// one other character (the one after `offset`, else the one before at the end of the text).
#[must_use]
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let offset = text.floor_char_boundary(offset);
    let after = text[offset..].chars().next();
    let (start, c) = match after {
        Some(c) => (offset, c),
        None => match text[..offset].char_indices().next_back() {
            Some((start, c)) => (start, c),
            None => return offset..offset,
        },
    };
    let kind = class(c);
    if kind == CharClass::Other {
        return start..start + c.len_utf8();
    }
    let from = text[..start]
        .char_indices()
        .rev()
        .take_while(|(_, c)| class(*c) == kind)
        .last()
        .map_or(start, |(at, _)| at);
    let to = text[start..]
        .char_indices()
        .find(|(_, c)| class(*c) != kind)
        .map_or(text.len(), |(at, _)| start + at);
    from..to
}

/// `highlights` (in order, not overlapping) with `selected` drawn on `background` (split where they cross it).
#[must_use]
pub fn with_selection(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    selected: Option<Range<usize>>,
    background: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(selected) = selected else {
        return highlights;
    };
    let mut out = Vec::with_capacity(highlights.len() + 2);
    let mut push = |range: Range<usize>, style: HighlightStyle| {
        let cuts = [
            range.start,
            selected.start.clamp(range.start, range.end),
            selected.end.clamp(range.start, range.end),
            range.end,
        ];
        for piece in cuts.windows(2) {
            let (from, to) = (piece[0], piece[1]);
            if from >= to {
                continue;
            }
            let mut style = style;
            if from >= selected.start && to <= selected.end {
                style.background_color = Some(background);
            }
            if style != HighlightStyle::default() {
                out.push((from..to, style));
            }
        }
    };
    let mut covered = 0;
    for (range, style) in highlights {
        if covered < range.start {
            push(covered..range.start, HighlightStyle::default());
        }
        covered = range.end;
        push(range, style);
    }
    if covered < selected.end {
        push(covered..selected.end, HighlightStyle::default());
    }
    out
}

/// How far `position` is left or right of `bounds`; nothing level with their inside.
fn across(bounds: Bounds<Pixels>, position: Point<Pixels>) -> Pixels {
    (bounds.left() - position.x)
        .max(position.x - bounds.right())
        .max(px(0.0))
}

/// The character boundary in `layout` nearest `position` (the start of the text above it, the end below it), on the
/// rows where its alignment draws them.
pub(crate) fn closest_index(layout: &TextLayout, position: Point<Pixels>) -> usize {
    let (Ok(index) | Err(index)) = layout.closest_index_for_position(position);
    index
}

/// A press of `click_count` (0 for a drag) at `position` as an offset in `content` and the click count it takes.
/// A clamped text draws only a start of `content` and "…", which stands for all the hidden rest: a place on it is the
/// end of `content`, and a double-click there selects the unit, as no word under it is drawn.
fn drawn_place(layout: &TextLayout, content: &str, position: Point<Pixels>, click_count: usize) -> (usize, usize) {
    content_place(&layout.text(), content, closest_index(layout, position), click_count)
}

/// [`drawn_place`] for `index` in the `drawn` text of `content`: a cut is a drawn text other than `content` that ends
/// in "…", as the byte counts don't tell it (a cut of one or two letters draws as many bytes or more).
fn content_place(drawn: &str, content: &str, index: usize, click_count: usize) -> (usize, usize) {
    let shown = drawn.strip_suffix('…').filter(|_| drawn != content).map(str::len);
    match (shown.is_some_and(|shown| index > shown), click_count) {
        (true, 2) => (content.len(), 3),
        (true, _) => (content.len(), click_count),
        (false, _) => (index, click_count),
    }
}

/// Where a selectable unit is: its selection, its message and its path among the message's blocks.
#[derive(Clone, Debug)]
pub struct Place {
    pub selection: TextSelection,
    pub message: MessageKey,
    pub path: Vec<usize>,
}

impl Place {
    /// The unit at `index` under this one (a line of a block of code).
    #[must_use]
    pub fn child(&self, index: usize) -> Self {
        let mut path = self.path.clone();
        path.push(index);
        Self { path, ..self.clone() }
    }

    fn spot(&self, offset: usize) -> Spot {
        Spot {
            message: self.message.clone(),
            path: self.path.clone(),
            offset,
        }
    }
}

/// A message's units' selection: the view's selection and the message's key, for `rich_text` to place each unit;
/// what a click on one of the message's pictures opens (the picture viewer), when the view opens them; and where a
/// click on a reply's quote goes (the quoted message, in the view), when the view goes there.
#[derive(Clone, Debug)]
pub struct Scope {
    pub selection: TextSelection,
    pub message: MessageKey,
    pub open: Option<OpenPicture>,
    pub quoted: Option<rich_text::OpenQuoted>,
    /// The words Find in chat found in the message, marked in its text.
    pub found: Vec<String>,
    /// Where the text drawn stands in the message, when it isn't the message's own (a card's: [`CARDS_PATH`]).
    pub within: Vec<usize>,
    /// Its selected text is drawn on the selection's colour; not under a cover of that colour.
    pub tinted: bool,
}

impl Scope {
    #[must_use]
    pub fn new(selection: &TextSelection, message: MessageKey) -> Self {
        Self {
            selection: selection.clone(),
            message,
            open: None,
            quoted: None,
            found: Vec::new(),
            within: Vec::new(),
            tinted: true,
        }
    }

    /// It, `terms` marked wherever its text holds them.
    #[must_use]
    pub fn finding(mut self, terms: &[String]) -> Self {
        self.found = terms.to_vec();
        self
    }

    /// It, a click on one of the message's pictures calling `open` with the picture's `src`.
    #[must_use]
    pub fn opening(mut self, open: OpenPicture) -> Self {
        self.open = Some(open);
        self
    }

    /// It, a click on one of the message's reply quotes calling `quoted` with the quoted message.
    #[must_use]
    pub fn quoting(mut self, quoted: rich_text::OpenQuoted) -> Self {
        self.quoted = Some(quoted);
        self
    }

    /// The unit at `path`.
    #[must_use]
    pub fn at(&self, path: &[usize]) -> Place {
        Place {
            selection: self.selection.clone(),
            message: self.message.clone(),
            path: [&self.within, path].concat(),
        }
    }

    /// It, for a text at `path` of the message.
    #[must_use]
    pub fn within(&self, path: Vec<usize>) -> Self {
        Self {
            within: path,
            ..self.clone()
        }
    }

    /// What the selected text of it is drawn on.
    #[must_use]
    pub fn background(&self, palette: Palette) -> Hsla {
        if self.tinted {
            colour(palette)
        } else {
            gpui::transparent_black()
        }
    }
}

/// A unit of styled text, selectable when it has a [`Place`], its links clickable (see the module docs).
pub struct SelectableText {
    id: ElementId,
    content: SharedString,
    text: StyledText,
    links: Vec<LinkRange>,
    place: Option<Place>,
}

impl SelectableText {
    /// `content` drawn with `highlights` (in order, not overlapping), its selected part (when `place` has one) on
    /// `background`; `links` open on a click.
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        content: SharedString,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        links: Vec<LinkRange>,
        place: Option<Place>,
        background: Hsla,
    ) -> Self {
        // a selection made before the text changed (an edit came) may fall inside a character
        let selected = place
            .as_ref()
            .and_then(|place| place.selection.range_in(&place.message, &place.path, content.len()))
            .map(|range| content.floor_char_boundary(range.start)..content.floor_char_boundary(range.end))
            .filter(|range| !range.is_empty());
        let text = StyledText::new(content.clone()).with_highlights(with_selection(highlights, selected, background));
        Self {
            id: id.into(),
            content,
            text,
            links,
            place,
        }
    }

    /// The text's layout, once laid out: where each index is drawn.
    #[must_use]
    pub fn layout(&self) -> &TextLayout {
        self.text.layout()
    }

    fn link_at(links: &[LinkRange], index: usize) -> Option<&LinkRange> {
        links.iter().find(|link| link.range.contains(&index))
    }

    /// The cursor over it: a pointing hand over a link, an I-beam over selectable text.
    fn cursor(&self, hitbox: &Hitbox, window: &mut Window) {
        if !hitbox.is_hovered(window) {
            return;
        }
        let layout = self.text.layout();
        let on_link = layout
            .index_for_position(window.mouse_position())
            .is_ok_and(|index| Self::link_at(&self.links, index).is_some());
        if on_link {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        } else if self.place.is_some() {
            window.set_cursor_style(CursorStyle::IBeam, hitbox);
        }
    }

    /// A press on it: a link's press is kept for its click; a selectable unit starts or extends the selection, or
    /// opens the right-click menu over one; a right-click on a link opens its menu (on this unit, `owner`).
    fn on_press(
        &self,
        hitbox: &Hitbox,
        pressed: &Rc<Cell<Option<usize>>>,
        owner: Option<GlobalElementId>,
        window: &mut Window,
    ) {
        let layout = self.text.layout().clone();
        let content = self.content.clone();
        let links = self.links.clone();
        let place = self.place.clone();
        let hitbox = hitbox.clone();
        let pressed = Rc::clone(pressed);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let link = layout
                .index_for_position(event.position)
                .ok()
                .and_then(|index| Self::link_at(&links, index));
            if event.button == MouseButton::Right
                && let Some(link) = link
            {
                if let Some(place) = &place {
                    place.selection.close_menu();
                }
                set_link_menu(
                    LinkMenu {
                        window: window.window_handle().window_id(),
                        owner: owner.clone(),
                        at: Some(event.position),
                        href: link.href.clone(),
                    },
                    cx,
                );
                cx.stop_propagation();
                window.refresh();
                return;
            }
            match event.button {
                MouseButton::Left => {
                    pressed.set(layout.index_for_position(event.position).ok());
                    if let Some(place) = &place {
                        let (offset, clicks) = drawn_place(&layout, &content, event.position, event.click_count);
                        place
                            .selection
                            .press(place.spot(offset), &content, clicks, event.modifiers.shift);
                        place.selection.make_active(cx);
                        window.refresh();
                    }
                }
                MouseButton::Right => {
                    // only a character under the pointer, not the nearest one
                    let under = layout.index_for_position(event.position).ok();
                    let on_selection =
                        |place: &&Place| under.is_some_and(|index| place.selection.contains(&place.spot(index)));
                    if let Some(place) = place.as_ref().filter(on_selection) {
                        place.selection.open_menu(event.position);
                        cx.stop_propagation();
                        window.refresh();
                    }
                }
                _ => {}
            }
        });
    }

    /// A drag with the left button: the selection's moving end follows the pointer while it is level with this unit
    /// and no other unit level with it is nearer across ([`TextSelection::takes_drag`]).
    fn on_drag(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let Some(place) = self.place.clone() else {
            return;
        };
        let layout = self.text.layout().clone();
        let content = self.content.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
            let level = event.position.y >= bounds.top() && event.position.y < bounds.bottom();
            if phase != DispatchPhase::Bubble
                || event.pressed_button != Some(MouseButton::Left)
                || !level
                || !place
                    .selection
                    .takes_drag(event.position, across(bounds, event.position))
            {
                return;
            }
            let (offset, _) = drawn_place(&layout, &content, event.position, 0);
            if place.selection.drag_to(place.spot(offset), &content) {
                window.refresh();
            }
        });
    }

    /// The left button up: the drag ends; a click that selected nothing on a link (pressed and let go on it) opens it.
    fn on_release(&self, hitbox: &Hitbox, pressed: &Rc<Cell<Option<usize>>>, window: &mut Window) {
        let layout = self.text.layout().clone();
        let links = self.links.clone();
        let place = self.place.clone();
        let hitbox = hitbox.clone();
        let pressed = Rc::clone(pressed);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if let Some(place) = &place
                && place.selection.release()
            {
                window.refresh();
            }
            let Some(down) = pressed.take() else { return };
            let selected = place.as_ref().is_some_and(|place| !place.selection.is_empty());
            if selected || !hitbox.is_hovered(window) {
                return;
            }
            let Ok(up) = layout.index_for_position(event.position) else {
                return;
            };
            if let Some(link) = Self::link_at(&links, down).filter(|link| link.range.contains(&up))
                && rich_text::opens(&link.href)
            {
                cx.open_url(&link.href);
            }
        });
    }
}

impl SelectableText {
    /// The link menu open on this unit (`id`) in this window, drawn over everything at the pointer it was opened at;
    /// one opened for a link without a unit ([`open_link_menu`]) is taken by the first unit drawn that holds the link,
    /// under the link's first letter.
    fn link_menu(&self, id: Option<&GlobalElementId>, window: &mut Window, cx: &mut App) {
        let Some(id) = id else { return };
        let Some(mut open) = cx.try_global::<LinkMenus>().and_then(|menus| menus.0.clone()) else {
            return;
        };
        if open.window != window.window_handle().window_id() {
            return;
        }
        match &open.owner {
            Some(owner) if owner == id => {}
            None => {
                let layout = self.text.layout();
                let Some(under) = self
                    .links
                    .iter()
                    .find(|link| link.href == open.href)
                    .and_then(|link| layout.position_for_index(link.range.start))
                else {
                    return;
                };
                open.owner = Some(id.clone());
                open.at = open.at.or(Some(under + point(px(0.0), layout.line_height())));
                set_link_menu(open.clone(), cx);
            }
            Some(_) => return,
        }
        let Some(at) = open.at else { return };
        let menu = link_menu_element(open.href, crate::theme::current(cx));
        let mut menu = anchored()
            .position(at)
            .snap_to_window_with_margin(px(8.0))
            .child(menu)
            .into_any_element();
        // laid out on its own (it is no child of the tree's layout), then drawn over everything once the tree is
        menu.layout_as_root(AvailableSpace::min_size(), window, cx);
        window.defer_draw(menu, window.element_offset(), MENU_PRIORITY, None);
    }
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.text.prepaint(None, inspector_id, bounds, state, window, cx);
        self.link_menu(id, window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        // the index a press landed on, kept across frames for its release
        let pressed = match id {
            Some(id) => window.with_element_state::<Rc<Cell<Option<usize>>>, _>(id, |state, _| {
                let state = state.unwrap_or_default();
                (Rc::clone(&state), state)
            }),
            None => Rc::default(),
        };
        self.cursor(hitbox, window);
        self.on_press(hitbox, &pressed, id.cloned(), window);
        self.on_drag(bounds, window);
        self.on_release(hitbox, &pressed, window);
        self.text
            .paint(None, inspector_id, bounds, &mut (), &mut (), window, cx);
    }
}

/// The right-click menu over a selection, at the pointer, while it is open: "Copy" (with `key`, the view's binding),
/// which runs `copy` and closes it; a press outside closes it.
pub fn menu(
    selection: &TextSelection,
    palette: Palette,
    key: Option<Kbd>,
    copy: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let at = selection.menu()?;
    let closing = selection.clone();
    let copying = selection.clone();
    let entry = menu_entry("selection-copy", Glyph::COPY, COPY, palette)
        .on_click(move |_, window, cx| {
            copy(window, cx);
            copying.close_menu();
            window.refresh();
        })
        .children(key);
    let menu = menu_surface("selection-menu", palette)
        .on_mouse_down_out(move |_, window, _| {
            closing.close_menu();
            window.refresh();
        })
        .child(entry);
    Some(
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.0)).child(menu))
            .with_priority(MENU_PRIORITY)
            .into_any_element(),
    )
}

/// Where a right-click menu is drawn among the deferred elements: over the view's popups.
const MENU_PRIORITY: usize = 2;

/// A right-click menu's surface: raised, bordered, rounded, its entries in a column.
fn menu_surface(id: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .w(px(MENU_WIDTH))
        .p_1()
        .flex()
        .flex_col()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .rounded_lg()
        .shadow_lg()
        .occlude()
}

/// A right-click menu's entry: its icon and its label, the hover's colour under it.
fn menu_entry(id: &'static str, glyph: Glyph, label: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .w_full()
        .h(px(32.0))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .cursor_pointer()
        .text_sm()
        .text_color(rgb(palette.foreground))
        .hover(move |row| row.bg(rgb(palette.hover)))
        .child(glyph.icon().size(px(14.0)))
        .child(div().flex_1().child(crate::l10n::tr(label)))
}

/// The open link menu, app-wide: one right-click menu is open at a time.
#[derive(Default)]
struct LinkMenus(Option<LinkMenu>);

impl Global for LinkMenus {}

/// A link menu: the window it is in, the unit it was opened on (none until one holding the link is drawn), where it
/// is drawn (where the pointer was; none: under the link) and the link's `href`.
#[derive(Clone, Debug)]
struct LinkMenu {
    window: WindowId,
    owner: Option<GlobalElementId>,
    at: Option<Point<Pixels>>,
    href: String,
}

fn set_link_menu(menu: LinkMenu, cx: &mut App) {
    cx.default_global::<LinkMenus>().0 = Some(menu);
}

/// Opens the right-click menu of the link to `href` in `window`, as a right-click on it would, under the link in the
/// first text drawn that holds it.
pub fn open_link_menu(href: &str, window: &mut Window, cx: &mut App) {
    set_link_menu(
        LinkMenu {
            window: window.window_handle().window_id(),
            owner: None,
            at: None,
            href: href.to_owned(),
        },
        cx,
    );
    window.refresh();
}

/// The `href` of the link whose right-click menu is open in `window`, while one is.
#[must_use]
pub fn link_menu(window: &Window, cx: &App) -> Option<String> {
    cx.try_global::<LinkMenus>()
        .and_then(|menus| menus.0.as_ref())
        .filter(|menu| menu.window == window.window_handle().window_id())
        .map(|menu| menu.href.clone())
}

/// Closes the link menu, wherever it is open.
pub fn close_link_menu(cx: &mut App) {
    if cx.try_global::<LinkMenus>().is_some_and(|menus| menus.0.is_some()) {
        cx.global_mut::<LinkMenus>().0 = None;
    }
}

/// A link's right-click menu, in Teams' order: "Open link" opens `href` (only an `http`, `https` or `mailto` one, as a
/// click does), "Copy link" puts it on the clipboard; either closes the menu, as a press outside it does.
fn link_menu_element(href: String, palette: Palette) -> AnyElement {
    let copied = href.clone();
    let copy = menu_entry("link-menu-copy", Glyph::LINK, COPY_LINK, palette).on_click(move |_, window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        close_link_menu(cx);
        window.refresh();
    });
    let open = rich_text::opens(&href).then(|| {
        menu_entry("link-menu-open", Glyph::OPEN_OUT, OPEN_LINK, palette).on_click(move |_, window, cx| {
            cx.open_url(&href);
            close_link_menu(cx);
            window.refresh();
        })
    });
    menu_surface("link-menu", palette)
        .on_mouse_down_out(|_, window, cx| {
            close_link_menu(cx);
            window.refresh();
        })
        .children(open)
        .child(copy)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(order: i64, path: &[usize], offset: usize) -> Spot {
        Spot {
            message: MessageKey::new((order, 0), format!("m{order}")),
            path: path.to_vec(),
            offset,
        }
    }

    #[test]
    fn a_place_on_the_ellipsis_of_a_cut_text_is_its_end_however_little_the_cut_hid() {
        let content = "made-up words";
        for drawn in ["made-up wor…", "made-up wo…", "made-up w…"] {
            let on_ellipsis = drawn.len();
            assert_eq!(
                content_place(drawn, content, on_ellipsis, 1),
                (content.len(), 1),
                "{drawn}"
            );
            assert_eq!(
                content_place(drawn, content, on_ellipsis, 2),
                (content.len(), 3),
                "{drawn}"
            );
            assert_eq!(content_place(drawn, content, 3, 2), (3, 2), "{drawn}");
        }
        assert_eq!(content_place("made-up…", "made-up…", 8, 2), (8, 2));
    }

    #[test]
    fn a_word_is_letters_and_digits_spaces_or_one_other_character() {
        let text = "Hello, wide world_1!";
        assert_eq!(word_at(text, 2), 0..5);
        assert_eq!(word_at(text, 5), 5..6);
        assert_eq!(word_at(text, 6), 6..7);
        assert_eq!(word_at(text, 14), 12..19);
        assert_eq!(word_at(text, text.len()), 19..20);
        assert_eq!(word_at("", 0), 0..0);
        assert_eq!(word_at("привет мир", 3), 0..12);
    }

    #[test]
    fn the_character_after_the_selection_is_not_in_it() {
        let selection = TextSelection::default();
        selection.select(spot(1, &[0], 6), spot(1, &[0], 0));
        assert!(selection.contains(&spot(1, &[0], 0)));
        assert!(selection.contains(&spot(1, &[0], 5)));
        assert!(!selection.contains(&spot(1, &[0], 6)));
    }

    #[test]
    fn a_unit_between_the_ends_is_selected_whole() {
        let selection = TextSelection::default();
        selection.select(spot(2, &[1], 4), spot(1, &[0], 3));
        let first = MessageKey::new((1, 0), "m1");
        let second = MessageKey::new((2, 0), "m2");
        assert_eq!(selection.range_in(&first, &[0], 10), Some(3..10));
        assert_eq!(selection.range_in(&first, &[1, 0], 6), Some(0..6));
        assert_eq!(selection.range_in(&second, &[0], 8), Some(0..8));
        assert_eq!(selection.range_in(&second, &[1], 8), Some(0..4));
        assert_eq!(selection.range_in(&second, &[2], 8), None);
        assert!(!selection.is_empty());
        let _ = selection.clear();
        assert!(selection.is_empty());
    }

    fn key(order: i64) -> MessageKey {
        MessageKey::new((order, 0), format!("m{order}"))
    }

    #[test]
    fn a_drag_over_several_messages_takes_them_whole_when_the_button_goes_up() {
        let selection = TextSelection::default();
        selection.set_messages((1..=5).map(key).collect());
        selection.press(spot(2, &[0], 3), "a message", 1, false);
        assert!(selection.drag_to(spot(4, &[1], 2), "more"));
        assert!(selection.release());
        assert_eq!(selection.range(), Some((Spot::start_of(key(2)), Spot::end_of(key(4)))));
        assert_eq!(selection.range_in(&key(2), &[0], 9), Some(0..9));
        assert_eq!(selection.range_in(&key(4), &[3], 4), Some(0..4));
        assert_eq!(selection.range_in(&key(5), &[0], 4), None);
        // a second release (another unit's handler) changes nothing
        assert!(!selection.release());
        // upward: the press's message whole to the top one's start
        selection.press(spot(4, &[0], 3), "a message", 1, false);
        assert!(selection.drag_to(spot(1, &[0], 2), "first"));
        assert!(selection.release());
        assert_eq!(selection.range(), Some((Spot::start_of(key(1)), Spot::end_of(key(4)))));
        assert!(selection.takes_whole());
        selection.select(Spot::start_of(key(3)), Spot::end_of(key(3)));
        assert!(selection.covers(&key(3)) && !selection.takes_whole());
    }

    #[test]
    fn a_message_is_covered_only_when_all_of_it_is_selected() {
        let selection = TextSelection::default();
        assert!(!selection.covers(&key(2)));
        selection.select(spot(1, &[0], 3), spot(3, &[0], 2));
        assert!(!selection.covers(&key(1)));
        assert!(selection.covers(&key(2)));
        assert!(!selection.covers(&key(3)));
        selection.select(Spot::end_of(key(3)), Spot::start_of(key(1)));
        assert!([1, 2, 3].map(key).iter().all(|message| selection.covers(message)));
        assert!(!selection.covers(&key(4)));
    }

    #[test]
    fn a_drag_inside_one_message_stays_as_dragged() {
        let selection = TextSelection::default();
        selection.set_messages((1..=3).map(key).collect());
        selection.press(spot(2, &[0], 1), "a message", 1, false);
        assert!(selection.drag_to(spot(2, &[1], 2), "more"));
        assert!(!selection.release());
        assert_eq!(selection.range(), Some((spot(2, &[0], 1), spot(2, &[1], 2))));
    }

    #[test]
    fn at_most_thirty_messages_from_the_press_are_taken_whole() {
        let selection = TextSelection::default();
        selection.set_messages((1..=40).map(key).collect());
        selection.press(spot(3, &[0], 1), "text", 1, false);
        let _ = selection.drag_to(spot(40, &[0], 2), "text");
        assert!(selection.release());
        assert_eq!(selection.range(), Some((Spot::start_of(key(3)), Spot::end_of(key(32)))));
        selection.press(spot(38, &[0], 1), "text", 1, false);
        let _ = selection.drag_to(spot(1, &[0], 2), "text");
        assert!(selection.release());
        assert_eq!(selection.range(), Some((Spot::start_of(key(9)), Spot::end_of(key(38)))));
        // exactly thirty stay as they are
        selection.press(spot(1, &[0], 1), "text", 1, false);
        let _ = selection.drag_to(spot(30, &[0], 2), "text");
        assert!(selection.release());
        assert_eq!(selection.range(), Some((Spot::start_of(key(1)), Spot::end_of(key(30)))));
    }

    #[gpui::test]
    fn a_selection_started_in_one_view_lets_another_view_s_go(cx: &mut gpui::TestAppContext) {
        let (posts, replies) = (TextSelection::default(), TextSelection::default());
        posts.select(spot(1, &[0], 0), spot(2, &[0], 3));
        assert!(!cx.update(|cx| posts.activate(cx)));
        replies.select(spot(5, &[0], 0), spot(5, &[0], 3));
        assert!(cx.update(|cx| replies.activate(cx)));
        assert!(posts.is_empty());
        assert!(!replies.is_empty());
        // the same view again lets nothing go
        assert!(!cx.update(|cx| replies.activate(cx)));
        assert!(!replies.is_empty());
    }

    #[test]
    fn the_selection_splits_the_highlights_it_crosses() {
        let bold = HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        let background = Hsla::default();
        let split = with_selection(vec![(2..6, bold)], Some(4..8), background);
        let selected = HighlightStyle {
            background_color: Some(background),
            ..HighlightStyle::default()
        };
        let both = HighlightStyle {
            background_color: Some(background),
            ..bold
        };
        assert_eq!(split, vec![(2..4, bold), (4..6, both), (6..8, selected)]);
    }

    #[test]
    fn a_drag_after_a_double_click_extends_by_words() {
        let selection = TextSelection::default();
        let text = "one two three";
        selection.press(spot(1, &[0], 5), text, 2, false);
        assert_eq!(selection.range(), Some((spot(1, &[0], 4), spot(1, &[0], 7))));
        assert!(selection.drag_to(spot(1, &[0], 10), text));
        assert_eq!(selection.range(), Some((spot(1, &[0], 4), spot(1, &[0], 13))));
        assert!(selection.drag_to(spot(1, &[0], 1), text));
        assert_eq!(selection.range(), Some((spot(1, &[0], 0), spot(1, &[0], 7))));
        selection.release();
        assert!(!selection.drag_to(spot(1, &[0], 12), text));
    }
}
