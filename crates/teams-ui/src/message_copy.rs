//! What a copy of selected message text puts on the clipboard, as Teams puts it: plain text and HTML.
//!
//! - **A selection inside one message** copies only the selected text ([`crate::selection::TextSelection::copied`]),
//!   each unit's part a line, and the same parts as HTML paragraphs (a list's items as a `ul` or `ol`); a post's
//!   subject and a card's texts are among its units.
//! - **A selection over several messages** copies each message from the first to the last whole, as Teams does:
//!   a header line `[<time>] <name>` (Teams' `[{{timestamp}}] {{name}}`, the time in Teams' locale formats,
//!   `crate::copy_time`), a channel post's subject, the text (a reply's quote as its sender's name over what it
//!   quotes), the reactions (`like 2 heart 1`, Teams' `{{emotion}} {{emotionCount}}`), each link preview's title and
//!   description and each file's name. A card a bot posted copies its message's text (Teams' "Card - access it on
//!   …" for a card alone). A system line (Teams' "control" item: a call's end, a member added) copies its header and
//!   its row's words (an empty line for a system line this build does not show), then `\r\n`. A deleted message
//!   copies its header alone. A recording's or a transcript's card and a channel's meeting copy nothing.
//! - **Plain text** is Teams' `innerText` of its copy: the parts of a message a line each (a list's items without
//!   their markers, which `innerText` leaves out), then a line of one space (its no-break space); **HTML** is each
//!   message as a `span` of paragraphs and lists with a no-break space after it, all in a `<span data-teams="true">`.
//! - **Only the sanitized model is read**: the HTML is written from `rich_text`'s laid-out blocks, its text escaped and
//!   only the model's own links (`http`, `https` or `mailto`) kept, never from a message's raw content.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

use gpui::ClipboardItem;
use teams_proto::chat::Marks;

use crate::card_view::CardText;
use crate::rich_text::{self, ListBlock, Rendered, Shape, TextBlock, Unit};

/// The clipboard's MIME type of the HTML form, the key it has in the clipboard item's metadata (as GPUI's Linux
/// clipboard reads another program's HTML).
pub const HTML_MIME: &str = "text/html";

/// What ends a system line's words in Teams' copy.
const CONTROL_END: &str = "\r\n";

/// A copy's two forms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copied {
    pub plain: String,
    pub html: String,
}

impl Copied {
    /// Both forms as one clipboard item: the text, and the HTML in its metadata.
    #[must_use]
    pub fn clipboard_item(&self) -> ClipboardItem {
        ClipboardItem::new_string_with_json_metadata(
            self.plain.clone(),
            HashMap::from([(HTML_MIME, self.html.clone())]),
        )
    }
}

/// One message as a copy over several messages gives it whole.
#[derive(Clone, Debug, Default)]
pub struct WholeMessage<'r> {
    /// `[<time>] <name>` ([`header`]).
    pub header: String,
    pub subject: Option<String>,
    /// Its text as drawn.
    pub rendered: Option<&'r Rendered>,
    /// The content of a message drawn as a card or not shown, which only a copy of it whole gives.
    pub stored: Option<&'r Rendered>,
    /// Its cards' texts as drawn, which only a selection inside it copies.
    pub card_texts: Vec<CardText>,
    /// Each reaction's key and how many gave it.
    pub reactions: Vec<(String, usize)>,
    /// Each link preview's title and description.
    pub previews: Vec<(String, Option<String>)>,
    /// Each file's name and its link.
    pub files: Vec<(String, Option<String>)>,
    /// A system line's words, in place of all else after the header (Teams' "control" item).
    pub line: Option<String>,
}

/// A message's header line in a copy, Teams' `[{{timestamp}}] {{name}}`.
#[must_use]
pub fn header(time: &str, name: &str) -> String {
    format!("[{time}] {name}")
}

impl WholeMessage<'_> {
    /// The text a copy of it whole gives.
    fn text(&self) -> Option<&Rendered> {
        self.rendered.or(self.stored)
    }

    /// Its plain lines, each a line of the copy.
    fn plain_lines(&self) -> Vec<String> {
        let mut lines = vec![self.header.clone()];
        lines.extend(self.subject.clone());
        for unit in self.text().map(rich_text::units).unwrap_or_default() {
            lines.extend(unit.quoted_by.map(str::to_owned));
            // Teams' copy reads the page's text, where a no-break space is a space
            lines.push(unit.copied(0..unit.len()).replace('\u{a0}', " "));
        }
        lines.extend(self.reactions_line());
        for (title, description) in &self.previews {
            lines.push(title.clone());
            lines.extend(description.clone());
        }
        lines.extend(self.files.iter().map(|(name, _)| name.clone()));
        lines.extend(self.line.as_ref().map(|line| format!("{line}{CONTROL_END}")));
        lines
    }

    fn reactions_line(&self) -> Option<String> {
        (!self.reactions.is_empty()).then(|| {
            self.reactions
                .iter()
                .map(|(key, count)| format!("{key} {count}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
    }

    /// It as HTML: a `span` of paragraphs and lists and a no-break space after them.
    fn html(&self) -> String {
        let mut html = String::from("<span>");
        paragraph(&mut html, &escape(&self.header));
        if let Some(subject) = &self.subject {
            subject_html(&mut html, subject);
        }
        if let Some(rendered) = self.text() {
            html.push_str(&shapes_html(&rich_text::shapes(rendered), &|unit| {
                let quoted_by = unit.quoted_by.map(|name| format!("<strong>{}</strong>", escape(name)));
                quoted_by.into_iter().chain([unit.copied_html(0..unit.len())]).collect()
            }));
        }
        if let Some(line) = self.reactions_line() {
            paragraph(&mut html, &escape(&line));
        }
        for (title, description) in &self.previews {
            paragraph(&mut html, &escape(title));
            if let Some(description) = description {
                paragraph(&mut html, &escape(description));
            }
        }
        for (name, link) in &self.files {
            match link.as_deref().filter(|link| allowed_link(link)) {
                Some(link) => paragraph(&mut html, &format!("<a href=\"{}\">{}</a>", escape(link), escape(name))),
                None => paragraph(&mut html, &escape(name)),
            }
        }
        if let Some(line) = &self.line {
            paragraph(&mut html, &format!("{}{CONTROL_END}", escape(line)));
        }
        html.push_str("&nbsp;</span>");
        html
    }
}

/// A copy of `messages` whole, in their order; `None` without any.
#[must_use]
pub fn whole(messages: &[WholeMessage<'_>]) -> Option<Copied> {
    if messages.is_empty() {
        return None;
    }
    let plain = messages
        .iter()
        .map(|message| format!("{}\n ", message.plain_lines().join("\n")))
        .collect::<Vec<_>>()
        .join("\n");
    let html = wrapped(&messages.iter().map(WholeMessage::html).collect::<String>());
    Some(Copied { plain, html })
}

/// `inner` in Teams' wrapper of a copy's HTML.
#[must_use]
pub fn wrapped(inner: &str) -> String {
    format!("<span data-teams=\"true\">{inner}</span>")
}

/// `inner` as a paragraph of `html`.
pub fn paragraph(html: &mut String, inner: &str) {
    let _ = write!(html, "<p>{inner}</p>");
}

/// A post's subject (or a part of it) as a bold paragraph.
pub fn subject_html(html: &mut String, subject: &str) {
    paragraph(html, &format!("<b>{}</b>", escape(subject)));
}

/// The paragraphs of a unit a copy gives: each paragraph's inner HTML, none for a unit it leaves out.
pub type UnitHtml<'a> = dyn Fn(&Unit<'_>) -> Vec<String> + 'a;

/// A part of a copy's HTML: a paragraph's inner HTML, or a list whole.
enum Part {
    Paragraph(String),
    List(String),
}

/// `shapes` (a message's, laid out) as HTML: each unit's paragraphs as `unit_html` gives them, and a list as a list
/// (Teams' copy renders a message's own content, so a list stays `ul` or `ol` with its items).
#[must_use]
pub fn shapes_html(shapes: &[Shape<'_>], unit_html: &UnitHtml<'_>) -> String {
    parts_html(&shape_parts(shapes, unit_html))
}

fn parts_html(parts: &[Part]) -> String {
    let mut html = String::new();
    for part in parts {
        match part {
            Part::Paragraph(inner) => paragraph(&mut html, inner),
            Part::List(list) => html.push_str(list),
        }
    }
    html
}

fn shape_parts(shapes: &[Shape<'_>], unit_html: &UnitHtml<'_>) -> Vec<Part> {
    let mut parts = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Unit(unit) => parts.extend(unit_html(unit).into_iter().map(Part::Paragraph)),
            Shape::List { list, items } => parts.extend(list_html(list, items, unit_html).map(Part::List)),
        }
    }
    parts
}

/// `list` as `ul` or `ol` of its items from the first to the last that gives anything, numbered from the first of
/// them; `None` without any. An item between them that gives nothing (a picture) stays as an empty item, so the
/// numbers after it are the drawn ones.
fn list_html(list: &ListBlock, items: &[Vec<Shape<'_>>], unit_html: &UnitHtml<'_>) -> Option<String> {
    let inners: Vec<Option<String>> = items
        .iter()
        .map(|item| match shape_parts(item, unit_html).as_slice() {
            [] => None,
            [Part::Paragraph(inner)] => Some(inner.clone()),
            parts => Some(parts_html(parts)),
        })
        .collect();
    let from = inners.iter().position(Option::is_some)?;
    let to = inners.iter().rposition(Option::is_some)?;
    let mut html = String::new();
    for inner in inners.get(from..=to).unwrap_or_default() {
        let _ = write!(html, "<li>{}</li>", inner.as_deref().unwrap_or_default());
    }
    if !list.ordered {
        return Some(format!("<ul>{html}</ul>"));
    }
    let start = u64::from(list.start) + u64::try_from(from).unwrap_or(u64::MAX);
    Some(if start == 1 {
        format!("<ol>{html}</ol>")
    } else {
        format!("<ol start=\"{start}\">{html}</ol>")
    })
}

/// `text` safe in HTML text and attribute values.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(c),
        }
    }
    escaped
}

/// Whether a link is one a copy keeps: `http`, `https` or `mailto`, as the model keeps only those.
fn allowed_link(link: &str) -> bool {
    let lower = link.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

/// `range` of `block`'s drawn text as HTML: its text escaped (an emoticon as its emoji, a line break as `<br>`), its
/// marks as `b`, `i`, `u`, `s` and `code`, and its links as `a`.
#[must_use]
pub fn paragraph_html(block: &TextBlock, range: Range<usize>) -> String {
    let range = outside_emoticons(block, range);
    let mut cuts = vec![range.start, range.end];
    for (piece, _) in &block.pieces {
        cuts.extend([piece.start, piece.end]);
    }
    for link in &block.links {
        cuts.extend([link.range.start, link.range.end]);
    }
    // an emoticon is copied whole, never cut
    cuts.retain(|cut| {
        (range.start..=range.end).contains(cut)
            && !block
                .emoticons
                .iter()
                .any(|emoticon| emoticon.range.start < *cut && *cut < emoticon.range.end)
    });
    cuts.sort_unstable();
    cuts.dedup();
    let mut html = String::new();
    let mut open: Option<&str> = None;
    for pair in cuts.windows(2) {
        let segment = pair[0]..pair[1];
        let link = block
            .links
            .iter()
            .find(|link| link.range.contains(&segment.start))
            .map(|link| link.href.as_str())
            .filter(|href| allowed_link(href));
        if link != open {
            if open.is_some() {
                html.push_str("</a>");
            }
            if let Some(href) = link {
                let _ = write!(html, "<a href=\"{}\">", escape(href));
            }
            open = link;
        }
        let marks = block
            .pieces
            .iter()
            .find(|(piece, _)| piece.contains(&segment.start))
            .map(|(_, style)| style.marks)
            .unwrap_or_default();
        let text = escape(&block.plain_range(segment)).replace('\n', "<br>");
        html.push_str(&marked(&text, marks));
    }
    if open.is_some() {
        html.push_str("</a>");
    }
    html
}

/// `range` widened to the edges of an emoticon an end of it falls inside, as [`TextBlock::plain_range`] copies it.
fn outside_emoticons(block: &TextBlock, range: Range<usize>) -> Range<usize> {
    let mut wide = range;
    for emoticon in &block.emoticons {
        if emoticon.range.start < wide.start && wide.start < emoticon.range.end {
            wide.start = emoticon.range.start;
        }
        if emoticon.range.start < wide.end && wide.end < emoticon.range.end {
            wide.end = emoticon.range.end;
        }
    }
    wide
}

/// `text` in the tags of `marks`.
fn marked(text: &str, marks: Marks) -> String {
    let tags: Vec<&str> = [
        (Marks::BOLD, "b"),
        (Marks::ITALIC, "i"),
        (Marks::UNDERLINE, "u"),
        (Marks::STRIKE, "s"),
        (Marks::CODE, "code"),
    ]
    .into_iter()
    .filter(|(mark, _)| marks.contains(*mark))
    .map(|(_, tag)| tag)
    .collect();
    let mut html = String::new();
    for tag in &tags {
        let _ = write!(html, "<{tag}>");
    }
    html.push_str(text);
    for tag in tags.iter().rev() {
        let _ = write!(html, "</{tag}>");
    }
    html
}
