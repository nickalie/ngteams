//! The compose box's text as a message's, and back, as the desktop's box sends it (`teams_ui::compose`).
//!
//! - **A draft** ([`Draft`]) is what the phone's box holds: its text, the ranges of its marks, its mentions (each
//!   by the MRI that the picker put in it, never read from typed text) and its links, and the kind of each line
//!   ([`LineKind`]: a paragraph, a bulleted or a numbered list's item, a quote's line). A range counts in UTF-16 units,
//!   as a Kotlin string does.
//! - **Sent** ([`message_of`]): each paragraph line a paragraph, the blank lines at either end left out, as the
//!   desktop's editor writes them (`teams_ui::editor::convert`): a space after a space, or at a line's edge, is a
//!   no-break space; an empty line between is `<p>&nbsp;</p>`. Next lines of one list kind are one list, each line an
//!   item; next quote lines are one quote, each line a paragraph in it. A web address that is not a link yet is made
//!   one, as Teams' box makes one. `teams-proto`'s [`MessageText`] renders the HTML, the mentions and a reply's quote
//!   from that one value.
//! - **A link's address** ([`link_address`]): the desktop's rule for what the format bar's Link makes of a typed
//!   address (`teams_app::compose::link_address`).
//! - **A reply** ([`quote_of`]): the quoted message's id, sender, sender's name, time and a one-line preview of its
//!   text, sent as the captured reply's quote, by the rules that the desktop shares (`teams_app::compose`).
//! - **An edit** ([`draft_of`]): the message's text loaded back as a draft with its marks, mentions and links, its
//!   reply's quote kept as it was, a flat list's items and a plain quote's lines as lines of their kind. A text with
//!   other formats (nested lists, headings, colours, code blocks, pictures) is not loaded, so an edit never drops what
//!   the box cannot show.
//! - **In a channel** ([`message_in`]): a mention of the channel or of its team ([`MentionTarget`]) goes in the form
//!   that `teams-proto` writes for one ([`teams_proto::chat::PlaceMentions`]), checked against the channel it goes to.
//! - **The mention picker** ([`mention_query`]): an `@` that starts a word, on the cursor's line, at most
//!   [`MENTION_QUERY_MAX`] characters back, and with no mention between it and the cursor, opens it.

use std::collections::{BTreeMap, HashMap};

pub use teams_app::compose::rich_text_of;
use teams_app::compose::{MENTION_QUERY_MAX, is_kept_quote, quote_line, quote_time};
use teams_proto::Mri;
use teams_proto::chat::{
    ComposeError, List, Marks, MentionKind, MentionedPlace, MessageText, Node, PlaceMentions, Quote, RichText,
    find_links,
};
use teams_store::Message;

use crate::rich::Mark;

/// What the compose box holds (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Draft {
    pub text: String,
    pub marks: Vec<MarkRange>,
    pub mentions: Vec<MentionRange>,
    pub links: Vec<LinkRange>,
    /// The kind of each line, in order; a line past its end is a paragraph.
    pub kinds: Vec<LineKind>,
}

/// What a line of a draft is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum LineKind {
    #[default]
    Paragraph,
    /// An item of a bulleted list.
    Bullet,
    /// An item of a numbered list.
    Numbered,
    /// A line of a quote.
    Quote,
}

/// A mark over `start..end` of a draft's text (UTF-16 units).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MarkRange {
    pub start: u32,
    pub end: u32,
    pub mark: Mark,
}

/// A mention of `mri` over `start..end` of a draft's text (UTF-16 units): the name shown.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MentionRange {
    pub start: u32,
    pub end: u32,
    pub mri: String,
    /// What `mri` names: a person, everyone in a group chat, or a channel or its team.
    pub kind: MentionTarget,
}

/// What a mention names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, uniffi::Enum)]
pub enum MentionTarget {
    /// A person (or a bot), by MRI.
    #[default]
    Person,
    /// Everyone in a group chat, by the chat's id.
    Everyone,
    /// The team's channel the message goes to, by its id.
    Channel,
    /// That channel's team, by its id (its general channel's).
    Team,
}

impl MentionTarget {
    fn of(kind: &MentionKind) -> Self {
        match kind {
            MentionKind::Everyone => Self::Everyone,
            MentionKind::Channel => Self::Channel,
            MentionKind::Team => Self::Team,
            _ => Self::Person,
        }
    }

    const fn place(self) -> Option<MentionedPlace> {
        match self {
            Self::Channel => Some(MentionedPlace::Channel),
            Self::Team => Some(MentionedPlace::Team),
            Self::Person | Self::Everyone => None,
        }
    }
}

/// Where a channel's message goes: the channel and its team, by their ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelPlace {
    pub channel: String,
    pub team: String,
}

/// A link to `href` over `start..end` of a draft's text (UTF-16 units).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LinkRange {
    pub start: u32,
    pub end: u32,
    pub href: String,
}

/// The mention that is typed before the cursor: where its `@` is (UTF-16 units) and what follows it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MentionQuery {
    pub at: u32,
    pub query: String,
}

/// The address that the format bar's Link makes of `typed` (see the module docs); `None` when it makes none.
#[uniffi::export]
#[must_use]
pub fn link_address(typed: &str) -> Option<String> {
    teams_app::compose::link_address(typed.trim())
}

/// The mention typed before `cursor` in `draft` (see the module docs); `None` when no `@` opens the picker.
#[uniffi::export]
#[must_use]
pub fn mention_query(draft: &Draft, cursor: u32) -> Option<MentionQuery> {
    let chars = Chars::of(&draft.text);
    let cursor = chars.index(cursor);
    let before = &chars.chars[..cursor];
    let at = before
        .iter()
        .rev()
        .take(MENTION_QUERY_MAX + 1)
        .take_while(|character| **character != '\n')
        .position(|character| *character == '@')
        .map(|back| cursor - 1 - back)?;
    let starts_word = at == 0 || before[at - 1].is_whitespace();
    let query: String = before[at + 1..].iter().collect();
    let crossed = draft.mentions.iter().any(|mention| {
        let (start, end) = (chars.index(mention.start), chars.index(mention.end));
        end > at && start < cursor
    });
    (starts_word && !crossed && !query.starts_with(char::is_whitespace)).then(|| MentionQuery {
        at: chars.offset(at),
        query,
    })
}

/// A text as its characters, with the UTF-16 offset of each.
struct Chars {
    chars: Vec<char>,
    /// The UTF-16 offset where each character starts, and the text's length last.
    offsets: Vec<u32>,
}

impl Chars {
    fn of(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let mut offsets = Vec::with_capacity(chars.len() + 1);
        let mut at = 0u32;
        for character in &chars {
            offsets.push(at);
            at = at.saturating_add(u32::try_from(character.len_utf16()).unwrap_or(2));
        }
        offsets.push(at);
        Self { chars, offsets }
    }

    /// The character at the UTF-16 offset `offset`, or the one it falls in; the text's length past its end.
    fn index(&self, offset: u32) -> usize {
        match self.offsets.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        }
        .min(self.chars.len())
    }

    fn offset(&self, index: usize) -> u32 {
        self.offsets.get(index).copied().unwrap_or_default()
    }
}

/// What covers one character of a draft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cover {
    marks: Marks,
    /// The index of the mention in the draft's list.
    mention: Option<usize>,
    /// The index of the link in the draft's list.
    link: Option<usize>,
}

/// The message that `draft` makes after `quotes` (a reply's, or the quote an edited message keeps); `None` when it
/// shows nothing.
///
/// # Errors
/// What `teams-proto` refuses in a message's text: a mention of anyone but a work account or everyone in a group chat,
/// a link that is not `http`, `https` or `mailto`, a text too long.
pub fn message_of(draft: &Draft, quotes: &[Node]) -> Result<Option<MessageText>, ComposeError> {
    message_in(draft, quotes, None)
}

/// [`message_of`] for a message in `place`, a team's channel (or a post's thread in it), when one is given: its
/// mentions of that channel and of its team go as such.
///
/// # Errors
/// As [`message_of`]; a mention of another channel or team, or of one outside a channel, too.
pub fn message_in(
    draft: &Draft,
    quotes: &[Node],
    place: Option<&ChannelPlace>,
) -> Result<Option<MessageText>, ComposeError> {
    let (nodes, mentioned) = nodes_of(draft);
    if nodes.is_empty() {
        return Ok(None);
    }
    let mut all = quotes.to_vec();
    all.extend(nodes);
    let text = RichText {
        nodes: all,
        truncated: false,
    };
    let items: BTreeMap<String, MentionedPlace> = mentioned
        .iter()
        .filter_map(|(item_id, _, kind)| Some((item_id.clone(), kind.place()?)))
        .collect();
    let mentioned = mentioned.into_iter().map(|(item_id, mri, _)| (item_id, mri));
    match place {
        Some(place) if !items.is_empty() => {
            let places = PlaceMentions {
                channel: place.channel.clone(),
                team: place.team.clone(),
                items,
            };
            MessageText::new_in_channel(&teams_proto::Cloud::Microsoft, text, mentioned, places)
        }
        _ => MessageText::new(text, mentioned),
    }
    .map(Some)
}

/// One mention of a draft: its `item_id`, its MRI and what it names.
type Mentioned = (String, Mri, MentionTarget);

/// The blocks of `draft`, and the MRI each of its mentions names by its `item_id` (`0`, `1`, … in order).
fn nodes_of(draft: &Draft) -> (Vec<Node>, Vec<Mentioned>) {
    let chars = Chars::of(&draft.text);
    let covers = covers(draft, &chars);
    let lines = lines(&chars.chars);
    let shown = |line: &(usize, usize)| {
        (line.0..line.1).any(|at| !chars.chars[at].is_whitespace() || covers[at].mention.is_some())
    };
    let (Some(first), Some(last)) = (lines.iter().position(shown), lines.iter().rposition(shown)) else {
        return (Vec::new(), Vec::new());
    };
    let kind = |index: usize| draft.kinds.get(index).copied().unwrap_or_default();
    let mut mentioned = Vec::new();
    let mut nodes = Vec::new();
    let mut index = first;
    while index <= last {
        let end = (index..=last)
            .find(|&next| kind(next) != kind(index))
            .unwrap_or(last + 1);
        let lines = lines[index..end].iter().map(|&(start, end)| {
            let text = spaced(&chars.chars[start..end]);
            let mut children = line_nodes(draft, &text, &covers[start..end], &mut mentioned);
            if children.is_empty() {
                children.push(plain("\u{a0}"));
            }
            children
        });
        match kind(index) {
            LineKind::Paragraph => nodes.extend(lines.map(Node::Paragraph)),
            LineKind::Bullet | LineKind::Numbered => nodes.push(Node::List(List {
                ordered: kind(index) == LineKind::Numbered,
                start: 1,
                items: lines.collect(),
            })),
            LineKind::Quote => nodes.push(Node::Quote(Quote {
                body: lines.map(Node::Paragraph).collect(),
                ..Quote::default()
            })),
        }
        index = end;
    }
    (nodes, mentioned)
}

/// What covers each character of `draft`'s text: its marks, its mention and its link. A mention or a link that
/// overlaps one before it is left out.
fn covers(draft: &Draft, chars: &Chars) -> Vec<Cover> {
    let mut covers = vec![Cover::default(); chars.chars.len()];
    let span = |start: u32, end: u32| chars.index(start)..chars.index(end).max(chars.index(start));
    for range in &draft.marks {
        for cover in &mut covers[span(range.start, range.end)] {
            cover.marks = cover.marks.with(marks(range.mark));
        }
    }
    for (index, mention) in draft.mentions.iter().enumerate() {
        let at = span(mention.start, mention.end);
        if !at.is_empty() && covers[at.clone()].iter().all(|cover| cover.mention.is_none()) {
            covers[at].iter_mut().for_each(|cover| cover.mention = Some(index));
        }
    }
    for (index, link) in draft.links.iter().enumerate() {
        let at = span(link.start, link.end);
        if covers[at.clone()]
            .iter()
            .all(|cover| cover.link.is_none() && cover.mention.is_none())
        {
            covers[at].iter_mut().for_each(|cover| cover.link = Some(index));
        }
    }
    covers
}

fn marks(mark: Mark) -> Marks {
    match mark {
        Mark::Bold => Marks::BOLD,
        Mark::Italic => Marks::ITALIC,
        Mark::Underline => Marks::UNDERLINE,
        Mark::Strike => Marks::STRIKE,
        Mark::Code => Marks::CODE,
    }
}

/// The lines of `chars` (start, end), without their `\n` (and a `\r` before it).
fn lines(chars: &[char]) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (at, character) in chars.iter().enumerate() {
        if *character == '\n' {
            let end = if at > start && chars[at - 1] == '\r' {
                at - 1
            } else {
                at
            };
            lines.push((start, end));
            start = at + 1;
        }
    }
    lines.push((start, chars.len()));
    lines
}

/// `line` with each space after a space, or at its edge, a no-break space, as a browser would otherwise drop it.
fn spaced(line: &[char]) -> Vec<char> {
    let mut spaced: Vec<char> = Vec::with_capacity(line.len());
    for (at, character) in line.iter().enumerate() {
        let edge = at == 0 || at + 1 == line.len();
        let after_space = spaced
            .last()
            .is_some_and(|before| *before == ' ' || *before == '\u{a0}');
        spaced.push(if *character == ' ' && (edge || after_space) {
            '\u{a0}'
        } else {
            *character
        });
    }
    spaced
}

/// The nodes of one line: its runs of one cover, a mention once, the runs of one link in one link, and the web
/// addresses of the rest made links.
fn line_nodes(draft: &Draft, text: &[char], covers: &[Cover], mentioned: &mut Vec<Mentioned>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let cover = covers[at];
        // a mention is one node, whatever marks cover part of its name
        let ends = |next: usize| match cover.mention {
            Some(_) => covers[next].mention != cover.mention,
            None => covers[next] != cover,
        };
        let end = (at..text.len()).find(|&next| ends(next)).unwrap_or(text.len());
        let run: String = text[at..end].iter().collect();
        if let Some(index) = cover.mention {
            let item_id = mentioned.len().to_string();
            let mention = &draft.mentions[index];
            mentioned.push((item_id.clone(), Mri::new(mention.mri.clone()), mention.kind));
            nodes.push(Node::Mention {
                item_id,
                text: run.replace('\u{a0}', " "),
            });
        } else if let Some(index) = cover.link {
            let run = Node::Text {
                text: run,
                marks: cover.marks,
            };
            match nodes.last_mut() {
                Some(Node::Link { href, children }) if *href == draft.links[index].href => children.push(run),
                _ => nodes.push(Node::Link {
                    href: draft.links[index].href.clone(),
                    children: vec![run],
                }),
            }
        } else {
            nodes.extend(linked(&run, cover.marks));
        }
        at = end;
    }
    nodes
}

/// `text` as runs of `marks`, each web address in it a link, as Teams' box links one ([`find_links`]).
fn linked(text: &str, marks: Marks) -> Vec<Node> {
    let run = |text: &str| Node::Text {
        text: text.to_owned(),
        marks,
    };
    let mut nodes = Vec::new();
    let mut at = 0;
    for found in find_links(text) {
        if found.range.start > at {
            nodes.push(run(&text[at..found.range.start]));
        }
        nodes.push(Node::Link {
            href: found.href,
            children: vec![run(&text[found.range.clone()])],
        });
        at = found.range.end;
    }
    if at < text.len() {
        nodes.push(run(&text[at..]));
    }
    nodes
}

fn plain(text: &str) -> Node {
    Node::Text {
        text: text.to_owned(),
        marks: Marks::NONE,
    }
}

/// The quote of `message` that a reply sends, its sender shown as `sender_name`; `None` for a message without a
/// sender.
#[must_use]
pub fn quote_of(message: &Message, sender_name: &str) -> Option<Node> {
    let sender = message.sender.clone()?;
    Some(Node::Quote(Quote {
        message_id: Some(message.id.clone()),
        sender: Some(sender),
        sender_name: Some(sender_name.to_owned()),
        time: Some(quote_time(message)),
        body: vec![plain(&preview_of(message))],
        forward: false,
    }))
}

/// `message`'s text on one line, as a reply quotes it.
#[must_use]
pub fn preview_of(message: &Message) -> String {
    quote_line(message, rich_text_of(message))
}

/// The MRI of each mention that a message's `properties.mentions` names, with what it names, by its `item_id`; nothing
/// when it is not in a captured form.
#[must_use]
pub fn mentioned(properties: Option<&str>) -> HashMap<String, (String, MentionTarget)> {
    let Some(properties) = properties.and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok()) else {
        return HashMap::new();
    };
    let message = serde_json::json!({ "id": "0", "properties": properties });
    match serde_json::from_value::<teams_proto::chat::Message>(message).map(|message| message.mentions()) {
        Ok(teams_proto::chat::Field::Known(mentions)) => mentions
            .into_iter()
            .filter_map(|mention| {
                let kind = MentionTarget::of(&mention.kind);
                Some((mention.item_id, (mention.mri?, kind)))
            })
            .collect(),
        _ => HashMap::new(),
    }
}

/// `text` loaded back as a draft for an edit, with the quotes it keeps; `mentioned` names the MRI of each mention by
/// its `item_id`. `None` when the text has what a draft cannot hold (see the module docs).
#[must_use]
pub fn draft_of(text: &RichText, mentioned: &HashMap<String, (String, MentionTarget)>) -> Option<(Draft, Vec<Node>)> {
    if text.truncated {
        return None;
    }
    let (quotes, rest): (Vec<Node>, Vec<Node>) = text.nodes.iter().cloned().partition(is_kept_quote);
    let mut loader = Loader {
        draft: Draft::default(),
        length: 0,
        line: 0,
        breaks: false,
        mentioned,
    };
    for node in &rest {
        match node {
            Node::Paragraph(children) => loader.line(LineKind::Paragraph, children, true)?,
            Node::List(List {
                ordered,
                start: 1,
                items,
            }) => {
                let kind = if *ordered { LineKind::Numbered } else { LineKind::Bullet };
                for item in items {
                    loader.line(kind, item_line(item)?, false)?;
                }
            }
            Node::Quote(quote) => {
                for line in quote_lines(&quote.body)? {
                    loader.line(LineKind::Quote, line, false)?;
                }
            }
            _ => return None,
        }
    }
    Some((loader.draft, quotes))
}

/// What a list's item holds on its one line: its inline nodes, or those of its one paragraph.
fn item_line(item: &[Node]) -> Option<&[Node]> {
    match item {
        [Node::Paragraph(children)] => Some(children),
        _ if item.iter().all(|node| !node.is_block()) => Some(item),
        _ => None,
    }
}

/// A plain quote's lines: each paragraph of its body, or its inline nodes as one line.
fn quote_lines(body: &[Node]) -> Option<Vec<&[Node]>> {
    if body.iter().all(|node| !node.is_block()) {
        return Some(vec![body]);
    }
    body.iter()
        .map(|node| match node {
            Node::Paragraph(children) => Some(children.as_slice()),
            _ => None,
        })
        .collect()
}

/// A draft as a text's nodes load into it.
struct Loader<'a> {
    draft: Draft,
    /// The draft's length in UTF-16 units.
    length: u32,
    /// How many lines the draft has.
    line: usize,
    /// Whether a break in the line now loaded starts another line; a list's item and a quote's line are one line.
    breaks: bool,
    mentioned: &'a HashMap<String, (String, MentionTarget)>,
}

impl Loader<'_> {
    /// Loads `children` as the next line, of `kind`; a break in it starts another line only where `breaks` says so,
    /// as a list's item is one line.
    fn line(&mut self, kind: LineKind, children: &[Node], breaks: bool) -> Option<()> {
        if self.line > 0 {
            self.push("\n");
        }
        self.line += 1;
        self.kind(kind);
        self.breaks = breaks;
        for child in children {
            self.inline(child, None)?;
        }
        Some(())
    }

    /// Sets the kind of the last line, the lines before it paragraphs unless set.
    fn kind(&mut self, kind: LineKind) {
        if kind == LineKind::Paragraph {
            return;
        }
        self.draft.kinds.resize(self.line, LineKind::Paragraph);
        if let Some(last) = self.draft.kinds.last_mut() {
            *last = kind;
        }
    }

    fn push(&mut self, text: &str) -> (u32, u32) {
        let text = text.replace('\u{a0}', " ");
        let start = self.length;
        self.length = self
            .length
            .saturating_add(u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX));
        self.draft.text.push_str(&text);
        (start, self.length)
    }

    /// Loads one node of a line, in the link `link` when one is given; `None` for a node a draft cannot hold.
    fn inline(&mut self, node: &Node, link: Option<&str>) -> Option<()> {
        match node {
            Node::Text { text, marks } => {
                let (start, end) = self.push(text);
                for (flag, mark) in [
                    (Marks::BOLD, Mark::Bold),
                    (Marks::ITALIC, Mark::Italic),
                    (Marks::UNDERLINE, Mark::Underline),
                    (Marks::STRIKE, Mark::Strike),
                    (Marks::CODE, Mark::Code),
                ] {
                    if marks.contains(flag) && start < end {
                        self.draft.marks.push(MarkRange { start, end, mark });
                    }
                }
                self.linked(start, end, link);
            }
            Node::Break if self.breaks => {
                self.push("\n");
                self.line += 1;
            }
            Node::Mention { item_id, text } if link.is_none() => {
                let (start, end) = self.push(text);
                let (mri, kind) = self.mentioned.get(item_id)?;
                self.draft.mentions.push(MentionRange {
                    start,
                    end,
                    mri: mri.clone(),
                    kind: *kind,
                });
            }
            Node::Link { href, children } if link.is_none() => {
                for child in children {
                    self.inline(child, Some(href))?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Adds `start..end` to the link `link`, the one before it when it ends there.
    fn linked(&mut self, start: u32, end: u32, link: Option<&str>) {
        let Some(href) = link else { return };
        if start == end {
            return;
        }
        match self.draft.links.last_mut() {
            Some(last) if last.end == start && last.href == href => last.end = end,
            _ => self.draft.links.push(LinkRange {
                start,
                end,
                href: href.to_owned(),
            }),
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/compose_draft.rs"]
mod tests;
