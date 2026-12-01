//! A message's sanitized rich text (`teams_proto::chat::RichText`), made flat for the app to draw: a list of blocks,
//! each a line of styled spans, a picture, a block of code, a rule or a table. The app never gets the HTML: only the
//! model that the parse kept, so no markup or script of a message reaches it.
//!
//! - **Paragraphs, headings, indents and list items** are text blocks. A list item's first text block carries its
//!   mark ("•", or its number and a dot) and its depth.
//! - **Quotes**: a block inside a quote carries its depth. A reply's quote starts with a header block (the quoted
//!   sender's name and time); a forwarded message's starts with a header that says so.
//! - **Inline**: bold, italic, underline, strike-through and code marks, a link's target, a mention, a span's colour,
//!   highlight and size, and a line break (`\n` in the text). An emoticon is its emoji (its `alt`).
//! - **Pictures**: a picture or a sticker ends the line and is a block of its own, with its `src` for the engine's
//!   download path and its given size. In a table cell, a picture is its `alt`.

use teams_app::chat_text::Clock;
use teams_proto::chat::{FontSize, Image, List, Marks, Node, Quote, RichText, SpanStyle, Table as ProtoTable};

/// The size of a span's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum TextSize {
    Small,
    #[default]
    Normal,
    Large,
}

/// A mark on a run of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    /// Inline code: a fixed-width font.
    Code,
}

/// A run of text with its style.
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Span {
    pub text: String,
    pub marks: Vec<Mark>,
    /// The target of a link (`http`, `https` or `mailto`).
    pub link: Option<String>,
    /// A mention of someone: drawn as Teams draws a mention.
    pub mention: bool,
    /// `0xRRGGBB`.
    pub color: Option<u32>,
    /// `0xRRGGBB`.
    pub highlight: Option<u32>,
    pub size: TextSize,
}

/// One cell of a table: a header's text is bold.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Cell {
    pub header: bool,
    pub spans: Vec<Span>,
}

/// One drawn part of a message.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Block {
    /// A line of text: a paragraph, a heading (`heading` 1 to 6, 0 for none), an indented paragraph (`indent` steps)
    /// or a list item (`mark` on its first block, `list` its depth, 0 outside a list).
    Text {
        spans: Vec<Span>,
        heading: u8,
        indent: u8,
        list: u8,
        mark: Option<String>,
        quote: u8,
    },
    /// A picture: `src` goes to the engine's download path; `width` and `height` are its given size in CSS pixels
    /// (0 when the message gives none).
    Picture {
        src: String,
        alt: Option<String>,
        width: u32,
        height: u32,
        quote: u8,
    },
    /// A block of code: its text as it came, lines and all.
    Code {
        text: String,
        quote: u8,
    },
    /// A horizontal rule.
    Rule {
        quote: u8,
    },
    Table {
        rows: Vec<Vec<Cell>>,
        quote: u8,
    },
    /// The top of a quote (at depth `quote`): a reply's quoted sender and time, or that it is a forwarded message.
    QuoteHeader {
        name: Option<String>,
        time: Option<String>,
        forwarded: bool,
        quote: u8,
    },
}

/// The blocks of `text`, its quotes' times on `clock`.
#[must_use]
pub fn blocks(text: &RichText, clock: &Clock) -> Vec<Block> {
    let mut builder = Builder {
        clock,
        blocks: Vec::new(),
        line: Vec::new(),
        place: Place::default(),
        mark: None,
    };
    builder.walk(&text.nodes, &Style::default());
    builder.end_line();
    builder.blocks
}

/// Where a block stands: in which quote, list, heading and indent.
#[derive(Clone, Copy, Default)]
struct Place {
    quote: u8,
    list: u8,
    heading: u8,
    indent: u8,
}

/// The style that a run inherits from the nodes around it.
#[derive(Clone, Default)]
struct Style {
    marks: Marks,
    link: Option<String>,
    span: SpanStyle,
}

struct Builder<'a> {
    clock: &'a Clock,
    blocks: Vec<Block>,
    line: Vec<Span>,
    place: Place,
    /// The mark of the list item whose first text block is still to come.
    mark: Option<String>,
}

impl Builder<'_> {
    fn walk(&mut self, nodes: &[Node], style: &Style) {
        for node in nodes {
            self.node(node, style);
        }
    }

    fn node(&mut self, node: &Node, style: &Style) {
        match node {
            Node::Text { .. } | Node::Break | Node::Mention { .. } | Node::Link { .. } | Node::Span { .. } => {
                self.inline_node(node, style);
            }
            Node::Image(image) if image.is_emoji() => {
                self.text(image.alt.as_deref().unwrap_or_default(), style, false);
            }
            Node::Image(image) => self.picture(image),
            Node::Sticker(sticker) => self.picture(&sticker.image),
            Node::Paragraph(children) => self.block(children, style, Place { ..self.place }),
            Node::Heading { level, children } => self.block(
                children,
                style,
                Place {
                    heading: *level,
                    ..self.place
                },
            ),
            Node::Indented { depth, children } => self.block(
                children,
                style,
                Place {
                    indent: *depth,
                    ..self.place
                },
            ),
            Node::Quote(quote) => self.quote(quote, style),
            Node::List(list) => self.list(list, style),
            Node::Code(code) => {
                self.end_line();
                let text = code.runs.iter().map(|run| run.text.as_str()).collect();
                self.blocks.push(Block::Code {
                    text,
                    quote: self.place.quote,
                });
            }
            Node::Rule => {
                self.end_line();
                self.blocks.push(Block::Rule {
                    quote: self.place.quote,
                });
            }
            Node::Table(table) => {
                self.end_line();
                self.blocks.push(Block::Table {
                    rows: cells(table),
                    quote: self.place.quote,
                });
            }
        }
    }

    /// A node inside a line: text, a break, a mention, a link or a styled span.
    fn inline_node(&mut self, node: &Node, style: &Style) {
        match node {
            Node::Text { text, marks } => {
                let style = Style {
                    marks: style.marks.with(*marks),
                    ..style.clone()
                };
                self.text(text, &style, false);
            }
            Node::Break => self.text("\n", style, false),
            Node::Mention { text, .. } => self.text(text, style, true),
            Node::Link { href, children } => {
                let style = Style {
                    link: Some(href.clone()),
                    ..style.clone()
                };
                self.walk(children, &style);
            }
            Node::Span { style: span, children } => {
                let style = Style {
                    span: style.span.under(*span),
                    ..style.clone()
                };
                self.walk(children, &style);
            }
            _ => {}
        }
    }

    fn list(&mut self, list: &List, style: &Style) {
        self.end_line();
        let outer = self.place;
        self.place.list = outer.list.saturating_add(1);
        for (at, item) in list.items.iter().enumerate() {
            self.end_line();
            self.mark = Some(if list.ordered {
                let number = u64::from(list.start) + u64::try_from(at).unwrap_or(u64::MAX);
                format!("{number}.")
            } else {
                "•".to_owned()
            });
            self.walk(item, style);
            self.end_line();
        }
        self.mark = None;
        self.place = outer;
    }

    /// `children` as a block of their own at `place`.
    fn block(&mut self, children: &[Node], style: &Style, place: Place) {
        self.end_line();
        let outer = self.place;
        self.place = place;
        self.walk(children, style);
        self.end_line();
        self.place = outer;
    }

    fn quote(&mut self, quote: &Quote, style: &Style) {
        self.end_line();
        let outer = self.place;
        self.place = Place {
            quote: outer.quote.saturating_add(1),
            ..Place::default()
        };
        let name = quote.sender_name.clone().filter(|name| !name.trim().is_empty());
        let time = quote
            .time
            .as_deref()
            .and_then(|time| time.trim().parse::<i64>().ok())
            .map(|ms| teams_app::chat_text::full_time(ms, self.clock));
        if quote.forward || name.is_some() || time.is_some() {
            self.blocks.push(Block::QuoteHeader {
                name,
                time,
                forwarded: quote.forward,
                quote: self.place.quote,
            });
        }
        self.walk(&quote.body, style);
        self.end_line();
        self.place = outer;
    }

    fn picture(&mut self, image: &Image) {
        self.end_line();
        let (width, height) = image.size.unwrap_or((0, 0));
        self.blocks.push(Block::Picture {
            src: image.src.clone(),
            alt: image.alt.clone().filter(|alt| !alt.trim().is_empty()),
            width,
            height,
            quote: self.place.quote,
        });
    }

    fn text(&mut self, text: &str, style: &Style, mention: bool) {
        if text.is_empty() {
            return;
        }
        let span = span(text, style, mention);
        match self.line.last_mut() {
            Some(last) if same_style(last, &span) => last.text.push_str(text),
            _ => self.line.push(span),
        }
    }

    /// Ends the line under way: a text block, when it holds any text.
    fn end_line(&mut self) {
        let mut spans = std::mem::take(&mut self.line);
        if spans.iter().all(|span| span.text.trim().is_empty()) {
            return;
        }
        // a space at a line's edge is none, as a browser sets it: a picture or a block ended the line there
        if let Some(first) = spans.first_mut() {
            first.text = first.text.trim_start_matches(' ').to_owned();
        }
        if let Some(last) = spans.last_mut() {
            last.text = last.text.trim_end_matches(' ').to_owned();
        }
        spans.retain(|span| !span.text.is_empty());
        let Place {
            quote,
            list,
            heading,
            indent,
        } = self.place;
        self.blocks.push(Block::Text {
            spans,
            heading,
            indent,
            list,
            mark: self.mark.take(),
            quote,
        });
    }
}

fn span(text: &str, style: &Style, mention: bool) -> Span {
    let marks = [
        (Marks::BOLD, Mark::Bold),
        (Marks::ITALIC, Mark::Italic),
        (Marks::UNDERLINE, Mark::Underline),
        (Marks::STRIKE, Mark::Strike),
        (Marks::CODE, Mark::Code),
    ]
    .into_iter()
    .filter(|(mark, _)| style.marks.contains(*mark))
    .map(|(_, mark)| mark)
    .collect();
    Span {
        text: text.to_owned(),
        marks,
        link: style.link.clone(),
        mention,
        color: style.span.color.map(|rgb| rgb.0),
        highlight: style.span.highlight.map(|rgb| rgb.0),
        size: match style.span.size {
            Some(FontSize::Small) => TextSize::Small,
            Some(FontSize::Large) => TextSize::Large,
            None => TextSize::Normal,
        },
    }
}

fn same_style(left: &Span, right: &Span) -> bool {
    Span {
        text: String::new(),
        ..left.clone()
    } == Span {
        text: String::new(),
        ..right.clone()
    }
}

/// A table's cells, each its text on one line of spans (a picture as its `alt`).
fn cells(table: &ProtoTable) -> Vec<Vec<Cell>> {
    table
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    let mut spans = Vec::new();
                    inline(&cell.nodes, &Style::default(), &mut spans);
                    Cell {
                        header: cell.header,
                        spans,
                    }
                })
                .collect()
        })
        .collect()
}

/// `nodes` as spans on one line: blocks run together, a block's edge a space.
fn inline(nodes: &[Node], style: &Style, spans: &mut Vec<Span>) {
    for node in nodes {
        let pushed = |spans: &mut Vec<Span>, text: &str, mention| {
            if !text.is_empty() {
                spans.push(span(text, style, mention));
            }
        };
        match node {
            Node::Text { text, marks } => {
                let style = Style {
                    marks: style.marks.with(*marks),
                    ..style.clone()
                };
                if !text.is_empty() {
                    spans.push(span(text, &style, false));
                }
            }
            Node::Break | Node::Rule => pushed(spans, " ", false),
            Node::Mention { text, .. } => pushed(spans, text, true),
            Node::Image(image) => pushed(spans, image.alt.as_deref().unwrap_or_default(), false),
            Node::Sticker(sticker) => pushed(
                spans,
                sticker
                    .label
                    .as_deref()
                    .or(sticker.image.alt.as_deref())
                    .unwrap_or_default(),
                false,
            ),
            Node::Code(code) => {
                let text: String = code.runs.iter().map(|run| run.text.as_str()).collect();
                pushed(spans, &text, false);
            }
            Node::Link { href, children } => {
                let style = Style {
                    link: Some(href.clone()),
                    ..style.clone()
                };
                inline(children, &style, spans);
            }
            Node::Span { style: span, children } => {
                let style = Style {
                    span: style.span.under(*span),
                    ..style.clone()
                };
                inline(children, &style, spans);
            }
            Node::Paragraph(children) | Node::Heading { children, .. } | Node::Indented { children, .. } => {
                inline(children, style, spans);
                pushed(spans, " ", false);
            }
            Node::Quote(quote) => inline(&quote.body, style, spans),
            Node::List(list) => {
                for item in &list.items {
                    inline(item, style, spans);
                    pushed(spans, " ", false);
                }
            }
            Node::Table(table) => {
                for cell in table.rows.iter().flatten() {
                    inline(&cell.nodes, style, spans);
                    pushed(spans, " ", false);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/rich_blocks.rs"]
mod tests;
