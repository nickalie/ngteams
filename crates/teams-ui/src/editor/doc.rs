//! The editor's document: blocks of styled runs, a place in them ([`Pos`]) and every edit the editor makes, kept apart
//! from drawing so it is tested on its own.
//!
//! - A [`Block`] is a paragraph, a heading, a line of a quote, a list item (bulleted or numbered, nested by its
//!   `indent`), a block of code or a horizontal rule; a paragraph's `indent` is Teams' "Increase indent". Its text is
//!   its runs' text one after the other; a `\n` in it is a line break (`<br>`) inside the block.
//! - A [`Run`] is text and its [`Attrs`]: the marks (bold, italic, underline, strikethrough, inline code), the span's
//!   colour, highlight and size, a link, or a mention. A mention's run is one atom: it is never merged with the text
//!   beside it, no place falls inside it, and a deletion that reaches it takes it whole.
//! - A [`Pos`] is a block and a byte offset in its text, always on a character boundary and never inside a mention.
//!   The document always has one block at least.

use std::ops::Range;

use teams_proto::chat::{Marks, SpanStyle, find_links};

/// What a run of text carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Attrs {
    pub marks: Marks,
    pub span: SpanStyle,
    /// The link it is, by its address.
    pub link: Option<String>,
    /// Whether the link is one made of a web address in the text ([`Block::autolink_in`]), so that it follows the text.
    pub auto: bool,
    /// Whether the user took a link off this text ("Remove link"), so that it is never made a link of again by itself.
    pub unlinked: bool,
    /// Whether this text is a plain web address of a loaded text ([`Block::hold_plain_addresses`]), so that it is not
    /// made a link of by itself until the user types or deletes text in it.
    pub held: bool,
    /// The mention it is, by whom it names (a work account's MRI, or a group chat's id for everyone in it).
    pub mention: Option<String>,
}

impl Attrs {
    /// The attributes text typed after a run with these goes on with: the same, but never a mention, and free to be
    /// made a link of.
    #[must_use]
    pub fn continued(&self) -> Self {
        Self {
            mention: None,
            unlinked: false,
            held: false,
            ..self.clone()
        }
    }

    /// Takes the link off.
    pub fn unlink(&mut self) {
        self.link = None;
        self.auto = false;
    }

    /// Takes the link off as "Remove link" does: for good, so that no web address in the text is linked again.
    pub fn remove_link(&mut self) {
        self.unlink();
        self.unlinked = true;
    }

    fn is_free(&self) -> bool {
        self.link.is_none() && !self.unlinked && self.mention.is_none() && !self.marks.contains(Marks::CODE)
    }
}

/// A run of text with its attributes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub attrs: Attrs,
}

impl Run {
    #[must_use]
    pub fn new(text: impl Into<String>, attrs: Attrs) -> Self {
        Self {
            text: text.into(),
            attrs,
        }
    }

    fn is_mention(&self) -> bool {
        self.attrs.mention.is_some()
    }
}

/// What kind of block it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Paragraph,
    /// A heading, its level 1 to 6 (Teams' paragraph styles make 1 to 3; a message read may hold the others).
    Heading(u8),
    /// A line of a quote; quote lines one after the other are one quote.
    Quote,
    /// An item of a bulleted list.
    Bullet,
    /// An item of a numbered list.
    Numbered,
    /// A block of code: its lines one text, split by `\n`.
    Code,
    /// A horizontal rule: no text.
    Rule,
    /// A picture pasted into the box, by its id in the editor's pictures (`crate::editor::pictures`): no text.
    Picture(u64),
}

impl Kind {
    /// Whether it is a block with no text of its own, taken whole (a rule, a picture).
    #[must_use]
    pub const fn is_atom(self) -> bool {
        matches!(self, Self::Rule | Self::Picture(_))
    }

    /// Whether it is a list's item.
    #[must_use]
    pub const fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Numbered)
    }
}

/// The deepest a list nests or a paragraph is indented.
pub const MAX_INDENT: u8 = 8;

/// A block of the document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// A list item's depth (0 the outermost list), or how many steps a paragraph is indented.
    pub indent: u8,
    pub runs: Vec<Run>,
}

impl Block {
    #[must_use]
    pub fn new(kind: Kind, indent: u8, runs: Vec<Run>) -> Self {
        let mut block = Self { kind, indent, runs };
        block.normalize();
        block
    }

    /// A paragraph of plain text.
    #[must_use]
    pub fn paragraph(text: &str) -> Self {
        Self::new(Kind::Paragraph, 0, vec![Run::new(text, Attrs::default())])
    }

    /// Its text.
    #[must_use]
    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    /// Its text's length, bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.runs.iter().map(|run| run.text.len()).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether it shows nothing: no text but whitespace and no mention (a rule shows itself).
    #[must_use]
    pub fn is_blank(&self) -> bool {
        !self.kind.is_atom()
            && self
                .runs
                .iter()
                .all(|run| !run.is_mention() && run.text.trim().is_empty())
    }

    /// Joins runs of the same attributes (never a mention's) and drops empty ones.
    pub fn normalize(&mut self) {
        let mut runs: Vec<Run> = Vec::with_capacity(self.runs.len());
        for run in std::mem::take(&mut self.runs) {
            if run.text.is_empty() {
                continue;
            }
            match runs.last_mut() {
                Some(last) if last.attrs == run.attrs && !last.is_mention() && !run.is_mention() => {
                    last.text.push_str(&run.text);
                }
                _ => runs.push(run),
            }
        }
        self.runs = runs;
    }

    /// Each run's range in the text.
    pub fn ranges(&self) -> impl Iterator<Item = (Range<usize>, &Run)> {
        let mut at = 0;
        self.runs.iter().map(move |run| {
            let start = at;
            at += run.text.len();
            (start..at, run)
        })
    }

    /// The mention atoms' ranges.
    #[must_use]
    pub fn mention_ranges(&self) -> Vec<Range<usize>> {
        self.ranges()
            .filter(|(_, run)| run.is_mention())
            .map(|(range, _)| range)
            .collect()
    }

    /// `offset` on a character boundary and outside a mention: moved to the mention's start, or its end with
    /// `forward`.
    #[must_use]
    pub fn snap(&self, offset: usize, forward: bool) -> usize {
        let text = self.text();
        let mut offset = text.floor_char_boundary(offset.min(text.len()));
        for range in self.mention_ranges() {
            if offset > range.start && offset < range.end {
                offset = if forward { range.end } else { range.start };
            }
        }
        offset
    }

    /// Splits the runs so that one starts at `offset` (outside a mention); the index of the run starting there.
    fn split_at(&mut self, offset: usize) -> usize {
        let mut at = 0;
        for index in 0..self.runs.len() {
            let len = self.runs[index].text.len();
            if offset == at {
                return index;
            }
            if offset < at + len {
                let tail = self.runs[index].text.split_off(offset - at);
                let attrs = self.runs[index].attrs.clone();
                self.runs.insert(index + 1, Run::new(tail, attrs));
                return index + 1;
            }
            at += len;
        }
        self.runs.len()
    }

    /// The runs of `range`, copied.
    #[must_use]
    pub fn slice(&self, range: Range<usize>) -> Vec<Run> {
        self.ranges()
            .filter_map(|(at, run)| {
                let start = at.start.max(range.start);
                let end = at.end.min(range.end);
                (start < end).then(|| Run::new(&run.text[start - at.start..end - at.start], run.attrs.clone()))
            })
            .collect()
    }

    /// Removes `range` (a mention it reaches goes whole).
    pub fn remove(&mut self, range: Range<usize>) {
        let start = self.snap(range.start, false);
        let end = self.snap(range.end, true);
        if start >= end {
            return;
        }
        self.release_cut_addresses(start..end);
        let first = self.split_at(start);
        let last = self.split_at(end);
        self.runs.drain(first..last);
        self.normalize();
        self.release_joined_at(start);
    }

    /// Puts `runs` at `offset`; the offset after them.
    pub fn insert_runs(&mut self, offset: usize, runs: Vec<Run>) -> usize {
        let offset = self.snap(offset, true);
        self.release_joined_at(offset);
        let len: usize = runs.iter().map(|run| run.text.len()).sum();
        let index = self.split_at(offset);
        self.runs.splice(index..index, runs);
        self.normalize();
        offset + len
    }

    /// Cuts the block at `offset`: what follows it, as runs.
    pub fn split_off(&mut self, offset: usize) -> Vec<Run> {
        let offset = self.snap(offset, true);
        self.release_joined_at(offset);
        let index = self.split_at(offset);
        let tail = self.runs.split_off(index);
        self.normalize();
        tail
    }

    /// The attributes of the character before `offset` (or after it at the start), as text typed there carries them:
    /// never a mention, and not a link at the link's end.
    #[must_use]
    pub fn attrs_at(&self, offset: usize) -> Attrs {
        let mut found = None;
        for (range, run) in self.ranges() {
            if range.start < offset && offset <= range.end {
                let mut attrs = run.attrs.continued();
                if offset == range.end {
                    attrs.unlink();
                }
                found = Some(attrs);
            } else if found.is_none() && offset == 0 && range.start == 0 {
                let mut attrs = run.attrs.continued();
                attrs.unlink();
                found = Some(attrs);
            }
        }
        found.unwrap_or_default()
    }

    /// Changes the attributes of the text in `range` with `change`.
    pub fn apply(&mut self, range: Range<usize>, change: &impl Fn(&mut Attrs)) {
        if range.start >= range.end {
            return;
        }
        let first = self.split_at(range.start);
        let last = self.split_at(range.end);
        for run in &mut self.runs[first..last] {
            change(&mut run.attrs);
        }
        self.normalize();
    }

    /// Makes a link of each web address in its text that overlaps `range` and is not in a link, a mention or inline
    /// code, as Teams' box does (`teams_proto::chat::find_links`). A block of code and an atom get none.
    pub fn autolink_in(&mut self, range: Range<usize>) {
        if self.kind == Kind::Code || self.kind.is_atom() {
            return;
        }
        for found in find_links(&self.text()) {
            if found.range.start < range.end && range.start < found.range.end && self.can_autolink(found.range.clone())
            {
                self.link_automatically(found.range, &found.href);
            }
        }
    }

    /// Links the web address whose word ends at `offset`, whitespace before `offset` passed: the one that a space or
    /// a new line typed at `offset` ends.
    pub fn autolink_word_before(&mut self, offset: usize) {
        let text = self.text();
        let before = text[..offset.min(text.len())].trim_end();
        let start = before
            .char_indices()
            .rev()
            .find(|&(_, character)| character.is_whitespace())
            .map_or(0, |(at, character)| at + character.len_utf8());
        self.autolink_in(start..before.len());
    }

    /// Makes each automatic link follow its text: one whose text is no longer the address it links to is taken off,
    /// and the address now at its place linked.
    pub fn refresh_autolinks(&mut self) {
        if self.kind == Kind::Code || !self.runs.iter().any(|run| run.attrs.auto) {
            return;
        }
        let found = find_links(&self.text());
        let mut changed = Vec::new();
        for (range, href) in self.links(true) {
            if !found.iter().any(|one| one.range == range && one.href == href) {
                self.apply(range.clone(), &Attrs::unlink);
                changed.push(range);
            }
        }
        for one in found {
            let touches = changed
                .iter()
                .any(|range| one.range.start <= range.end && range.start <= one.range.end);
            if touches && self.can_autolink(one.range.clone()) {
                self.link_automatically(one.range, &one.href);
            }
        }
    }

    /// Marks each link whose text is the web address it links to as automatic, so that it follows its text as one
    /// typed does ([`Self::refresh_autolinks`]): a link of a message loaded to be edited.
    pub fn adopt_autolinks(&mut self) {
        if self.kind == Kind::Code {
            return;
        }
        let found = find_links(&self.text());
        for (range, href) in self.links(false) {
            if found.iter().any(|one| one.range == range && one.href == href) {
                self.link_automatically(range, &href);
            }
        }
    }

    /// Marks each web address in its plain text as held ([`Attrs::held`]), so that it stays plain text as it was
    /// loaded until the user types or deletes text in it.
    pub fn hold_plain_addresses(&mut self) {
        if self.kind == Kind::Code {
            return;
        }
        for one in find_links(&self.text()) {
            if self.all(one.range.clone(), &Attrs::is_free) == Some(true) {
                self.apply(one.range, &|attrs: &mut Attrs| attrs.held = true);
            }
        }
    }

    /// Frees from its hold ([`Attrs::held`]) each web address that a deletion of `range` cuts into but does not take
    /// whole: the user changed it, as typing in it does.
    fn release_cut_addresses(&mut self, range: Range<usize>) {
        if !self.is_holding() {
            return;
        }
        for one in find_links(&self.text()) {
            let cut = one.range.start < range.end && range.start < one.range.end;
            let whole = range.start <= one.range.start && one.range.end <= range.end;
            if cut && !whole {
                self.release(&one.range);
            }
        }
    }

    /// Frees from its hold the web address with text on both sides of `offset`: one that a deletion joined there,
    /// or that text put or a cut made there divides.
    fn release_joined_at(&mut self, offset: usize) {
        if !self.is_holding() {
            return;
        }
        for one in find_links(&self.text()) {
            if one.range.start < offset && offset < one.range.end {
                self.release(&one.range);
            }
        }
    }

    fn is_holding(&self) -> bool {
        self.runs.iter().any(|run| run.attrs.held)
    }

    /// Frees each run that `range` touches from its hold. It splits no run, so that a mention next to it stays whole.
    fn release(&mut self, range: &Range<usize>) {
        let mut at = 0;
        for run in &mut self.runs {
            let start = at;
            at += run.text.len();
            if start < range.end && range.start < at {
                run.attrs.held = false;
            }
        }
        self.normalize();
    }

    /// Whether the web address at `range` may be made a link of by itself: it is free, and not all of it is held.
    fn can_autolink(&self, range: Range<usize>) -> bool {
        self.all(range.clone(), &Attrs::is_free) == Some(true)
            && self.all(range, &|attrs: &Attrs| attrs.held) != Some(true)
    }

    /// Each link that is automatic or not as `auto` asks: its text's range and its address.
    fn links(&self, auto: bool) -> Vec<(Range<usize>, String)> {
        let mut links: Vec<(Range<usize>, String)> = Vec::new();
        for (range, run) in self.ranges() {
            let Some(href) = run.attrs.link.as_ref().filter(|_| run.attrs.auto == auto) else {
                continue;
            };
            match links.last_mut() {
                Some((last, last_href)) if last.end == range.start && last_href == href => last.end = range.end,
                _ => links.push((range, href.clone())),
            }
        }
        links
    }

    fn link_automatically(&mut self, range: Range<usize>, href: &str) {
        self.apply(range, &|attrs: &mut Attrs| {
            attrs.link = Some(href.to_owned());
            attrs.auto = true;
        });
    }

    /// Whether every run in `range` (one at least) has what `test` asks.
    #[must_use]
    pub fn all(&self, range: Range<usize>, test: &impl Fn(&Attrs) -> bool) -> Option<bool> {
        let mut seen = false;
        for (at, run) in self.ranges() {
            if at.end <= range.start || at.start >= range.end {
                continue;
            }
            seen = true;
            if !test(&run.attrs) {
                return Some(false);
            }
        }
        seen.then_some(true)
    }
}

/// A place in the document: a block and a byte offset in its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub block: usize,
    pub offset: usize,
}

impl Pos {
    #[must_use]
    pub const fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

/// The selection: where it started and where it ends (the cursor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    #[must_use]
    pub const fn caret(at: Pos) -> Self {
        Self { anchor: at, head: at }
    }

    /// Its ends in order.
    #[must_use]
    pub fn range(&self) -> (Pos, Pos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// The document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    pub blocks: Vec<Block>,
}

impl Default for Doc {
    fn default() -> Self {
        Self {
            blocks: vec![Block::default()],
        }
    }
}

impl Doc {
    /// A document of `blocks`; one empty paragraph when there are none.
    #[must_use]
    pub fn new(blocks: Vec<Block>) -> Self {
        if blocks.is_empty() {
            Self::default()
        } else {
            Self { blocks }
        }
    }

    /// Links the web address at the end of its last text, as Teams' box links the address that Enter ends when it
    /// sends ([`Block::autolink_word_before`]).
    pub fn autolink_end(&mut self) {
        if let Some(block) = self
            .blocks
            .iter_mut()
            .rev()
            .find(|block| !block.text().trim().is_empty())
        {
            block.autolink_word_before(block.len());
        }
    }

    /// Links the web addresses that overlap the text between `start` and `end` ([`Block::autolink_in`]): those a
    /// paste brought.
    pub fn autolink_between(&mut self, start: Pos, end: Pos) {
        for index in self.blocks_of(start, end) {
            let block = &mut self.blocks[index];
            let from = if index == start.block { start.offset } else { 0 };
            let to = if index == end.block { end.offset } else { block.len() };
            block.autolink_in(from..to);
        }
    }

    /// Makes each automatic link in its blocks follow its text ([`Block::refresh_autolinks`]).
    pub fn refresh_autolinks(&mut self) {
        self.blocks.iter_mut().for_each(Block::refresh_autolinks);
    }

    /// Plain text, a line per block.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.blocks.iter().map(Block::text).collect::<Vec<_>>().join("\n")
    }

    /// Whether it shows nothing.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.blocks.iter().all(Block::is_blank)
    }

    /// The end of the document.
    #[must_use]
    pub fn end(&self) -> Pos {
        let last = self.blocks.len() - 1;
        Pos::new(last, self.blocks[last].len())
    }

    /// `pos` inside the document, on a boundary and outside a mention (moved forward with `forward`).
    #[must_use]
    pub fn clamp(&self, pos: Pos, forward: bool) -> Pos {
        let block = pos.block.min(self.blocks.len() - 1);
        Pos::new(block, self.blocks[block].snap(pos.offset, forward))
    }

    /// The text between two places, a `\n` between blocks.
    #[must_use]
    pub fn text_between(&self, start: Pos, end: Pos) -> String {
        self.fragment(start, end)
            .iter()
            .map(Block::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The blocks between two places, cut at them.
    #[must_use]
    pub fn fragment(&self, start: Pos, end: Pos) -> Vec<Block> {
        (start.block..=end.block.min(self.blocks.len() - 1))
            .map(|index| {
                let block = &self.blocks[index];
                let from = if index == start.block { start.offset } else { 0 };
                let to = if index == end.block { end.offset } else { block.len() };
                Block {
                    kind: block.kind,
                    indent: block.indent,
                    runs: block.slice(from..to),
                }
            })
            .collect()
    }

    /// Deletes what is between two places (in order); where they meet.
    pub fn delete(&mut self, start: Pos, end: Pos) -> Pos {
        if start.block == end.block {
            let block = &mut self.blocks[start.block];
            let from = block.snap(start.offset, false);
            block.remove(from..end.offset);
            return Pos::new(start.block, from);
        }
        let tail_block = &mut self.blocks[end.block];
        tail_block.release_cut_addresses(0..end.offset);
        let tail = tail_block.split_off(end.offset);
        let tail_kind = (tail_block.kind, tail_block.indent);
        let head = &mut self.blocks[start.block];
        let from = head.snap(start.offset, false);
        let len = head.len();
        head.release_cut_addresses(from..len);
        head.split_off(from);
        if head.kind.is_atom() {
            // a rule has no text to join: what follows takes its place
            (head.kind, head.indent) = tail_kind;
        }
        head.insert_runs(from, tail);
        head.release_joined_at(from);
        self.blocks.drain(start.block + 1..=end.block);
        Pos::new(start.block, from)
    }

    /// Puts `blocks` (a fragment: [`Self::fragment`]) at `at`; the place after them. One block's runs go into the
    /// block at `at`; more split it, the first joining its start and the last its end.
    pub fn insert_fragment(&mut self, at: Pos, mut fragment: Vec<Block>) -> Pos {
        let at = self.clamp(at, true);
        if fragment.is_empty() {
            return at;
        }
        let host_kind = self.blocks[at.block].kind;
        if fragment.len() == 1 && !fragment[0].kind.is_atom() && !host_kind.is_atom() {
            let one = fragment.remove(0);
            let host = &mut self.blocks[at.block];
            if host.is_empty() && one.kind == Kind::Code {
                // code pasted on an empty line is a block of code; other text, copied within its block, takes the
                // line's kind (an empty list item stays one)
                (host.kind, host.indent) = (one.kind, one.indent);
            }
            let offset = host.insert_runs(at.offset, one.runs);
            return Pos::new(at.block, offset);
        }
        let mut head = self.blocks.remove(at.block);
        let tail = if head.kind.is_atom() {
            Block::default()
        } else {
            let runs = head.split_off(at.offset);
            Block::new(head.kind, head.indent, runs)
        };
        let first = fragment.remove(0);
        let mut out = Vec::with_capacity(fragment.len() + 3);
        if !head.kind.is_atom() && !first.kind.is_atom() {
            if head.is_empty() {
                (head.kind, head.indent) = (first.kind, first.indent);
            }
            let len = head.len();
            head.insert_runs(len, first.runs);
            out.push(head);
        } else {
            // an empty line before a rule pasted on it goes
            if head.kind.is_atom() || !head.is_empty() {
                out.push(head);
            }
            out.push(first);
        }
        out.extend(fragment);
        let caret = match out.last_mut() {
            Some(last) if !last.kind.is_atom() => {
                let end = last.len();
                last.insert_runs(end, tail.runs);
                Pos::new(out.len() - 1, end)
            }
            _ => {
                out.push(tail);
                Pos::new(out.len() - 1, 0)
            }
        };
        self.blocks.splice(at.block..at.block, out);
        Pos::new(at.block + caret.block, caret.offset)
    }

    /// Cuts the block at `at` in two (Enter); the start of the new one. A list item, a quote line and an indented
    /// paragraph go on as their kind; after a heading or a rule comes a paragraph.
    pub fn split(&mut self, at: Pos) -> Pos {
        let at = self.clamp(at, true);
        let block = &mut self.blocks[at.block];
        let tail = block.split_off(at.offset);
        let (kind, indent) = match block.kind {
            Kind::Heading(_) if tail.is_empty() => (Kind::Paragraph, 0),
            Kind::Rule | Kind::Picture(_) => (Kind::Paragraph, 0),
            kind => (kind, block.indent),
        };
        if at.offset == 0 && matches!(block.kind, Kind::Heading(_)) && !tail.is_empty() {
            // Enter at a heading's start pushes it down, an empty paragraph above it
            let heading = block.kind;
            block.kind = Kind::Paragraph;
            self.blocks.insert(at.block + 1, Block::new(heading, 0, tail));
            return Pos::new(at.block + 1, 0);
        }
        self.blocks.insert(at.block + 1, Block::new(kind, indent, tail));
        Pos::new(at.block + 1, 0)
    }

    /// Puts `text` (no `\n`, or line breaks within the block) at `at` with `attrs`; the place after it.
    pub fn insert_text(&mut self, at: Pos, text: &str, attrs: Attrs) -> Pos {
        let at = self.clamp(at, true);
        if self.blocks[at.block].kind.is_atom() {
            // typing on a rule types in a paragraph after it
            self.blocks.insert(at.block + 1, Block::default());
            return self.insert_text(Pos::new(at.block + 1, 0), text, attrs);
        }
        let offset = self.blocks[at.block].insert_runs(at.offset, vec![Run::new(text, attrs)]);
        Pos::new(at.block, offset)
    }

    /// The blocks a selection from `start` to `end` touches.
    #[must_use]
    pub fn blocks_of(&self, start: Pos, end: Pos) -> Range<usize> {
        start.block..(end.block + 1).min(self.blocks.len())
    }

    /// Changes the attributes of the text between `start` and `end` with `change`.
    pub fn apply(&mut self, start: Pos, end: Pos, change: &impl Fn(&mut Attrs)) {
        for index in self.blocks_of(start, end) {
            let block = &mut self.blocks[index];
            let from = if index == start.block { start.offset } else { 0 };
            let to = if index == end.block { end.offset } else { block.len() };
            block.apply(from..to, change);
        }
    }

    /// Whether all the text between `start` and `end` has what `test` asks; `None` when there is none.
    #[must_use]
    pub fn all(&self, start: Pos, end: Pos, test: &impl Fn(&Attrs) -> bool) -> Option<bool> {
        let mut seen = None;
        for index in self.blocks_of(start, end) {
            let block = &self.blocks[index];
            let from = if index == start.block { start.offset } else { 0 };
            let to = if index == end.block { end.offset } else { block.len() };
            match block.all(from..to, test) {
                Some(false) => return Some(false),
                Some(true) => seen = Some(true),
                None => {}
            }
        }
        seen
    }

    /// The place one character before `at` (across a block's start, over a mention whole); `None` at the start.
    #[must_use]
    pub fn before(&self, at: Pos) -> Option<Pos> {
        if at.offset == 0 {
            return at
                .block
                .checked_sub(1)
                .map(|block| Pos::new(block, self.blocks[block].len()));
        }
        let block = &self.blocks[at.block];
        let text = block.text();
        let previous = text[..at.offset].chars().next_back().map_or(0, char::len_utf8);
        Some(Pos::new(at.block, block.snap(at.offset - previous, false)))
    }

    /// The place one character after `at`; `None` at the end.
    #[must_use]
    pub fn after(&self, at: Pos) -> Option<Pos> {
        let block = &self.blocks[at.block];
        if at.offset >= block.len() {
            return (at.block + 1 < self.blocks.len()).then(|| Pos::new(at.block + 1, 0));
        }
        let text = block.text();
        let next = text[at.offset..].chars().next().map_or(0, char::len_utf8);
        Some(Pos::new(at.block, block.snap(at.offset + next, true)))
    }

    /// The start of the word before `at` (over spaces first), or of the block.
    #[must_use]
    pub fn word_before(&self, at: Pos) -> Pos {
        if at.offset == 0 {
            return self.before(at).unwrap_or(at);
        }
        let text = self.blocks[at.block].text();
        let head = &text[..at.offset];
        let trimmed = head.trim_end();
        let word_start = trimmed
            .char_indices()
            .rev()
            .take_while(|(_, c)| !c.is_whitespace())
            .last()
            .map_or(trimmed.len(), |(index, _)| index);
        Pos::new(at.block, self.blocks[at.block].snap(word_start, false))
    }

    /// The end of the word after `at` (over spaces first), or of the block.
    #[must_use]
    pub fn word_after(&self, at: Pos) -> Pos {
        let block = &self.blocks[at.block];
        if at.offset >= block.len() {
            return self.after(at).unwrap_or(at);
        }
        let text = block.text();
        let tail = &text[at.offset..];
        let spaces = tail.len() - tail.trim_start().len();
        let word = tail[spaces..]
            .char_indices()
            .find(|(_, c)| c.is_whitespace())
            .map_or(tail.len() - spaces, |(index, _)| index);
        Pos::new(at.block, block.snap(at.offset + spaces + word, true))
    }
}
