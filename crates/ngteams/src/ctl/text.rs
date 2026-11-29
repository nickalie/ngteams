//! A message's text as `ngteamsctl` gives it: plain text that keeps the structure the chat view draws, and that
//! structure as [`TextParts`] (the marks are in `teams_ctl::protocol::text`'s docs).
//!
//! It is read from the sanitized [`RichText`] that the view draws, never from the raw content, so that the text tells
//! a reader what the view shows: a quote is someone else's words, a link opens its URL, a mention names a person.
//! The mentions' MRIs and a forward's origin come from the message's `properties`, as the view reads them.

use teams_ctl::protocol::{CUT_MARK, ForwardedRow, HyperlinkRow, MentionRow, QuoteRow, TextParts};
use teams_proto::chat::{
    Code, EVERYONE_MENTION_NAME, Forwarded, List, Mention, MentionKind, Node, Quote, RichText, Table, parse_html,
};
use teams_store::Message;
use teams_ui::{forwarded::forwarded_from, rich_text::read_mentions};

/// A message's text and its structure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marked {
    pub text: String,
    pub parts: TextParts,
}

/// The text of `message`, a message with rich content; `forward_name` is the name of a forwarded message's original
/// sender, when the caller knows it (else the header names their MRI).
#[must_use]
pub fn of_message(message: &Message, forward_name: Option<&str>) -> Marked {
    let mentions = read_mentions(message.properties.as_deref());
    let origin = forwarded_from(message.properties.as_deref()).map(|forwarded| origin(&forwarded, forward_name));
    marked(&parse_html(&message.content), &mentions, origin)
}

/// `rich` as text with its marks, its mentions named as `mentions` list them, a forward's header from `origin`.
#[must_use]
pub fn marked(rich: &RichText, mentions: &[Mention], origin: Option<ForwardedRow>) -> Marked {
    let mut writer = Writer {
        mentions,
        own_only: false,
        origin_named: false,
        parts: TextParts {
            forwarded: origin,
            truncated: rich.truncated,
            ..TextParts::default()
        },
    };
    let mut text = String::new();
    writer.walk(&rich.nodes, &mut text, false);
    let mut text = text.trim_end().to_owned();
    let mut parts = writer.parts;
    if text.len() > MAX_TEXT {
        clip(&mut text, MAX_TEXT);
        text.truncate(text.trim_end().len());
        parts.truncated = true;
    }
    clip_rows(&mut parts);
    if parts.truncated {
        new_line(&mut text);
        text.push_str(CUT_MARK);
    }
    Marked { text, parts }
}

/// The most bytes of text a message gives, and again of its rows together: nested lists and quotes indent each line
/// again, and an `<a>` that is open is made again in each paragraph, so that the rows can grow far past the content,
/// and a row must fit on its line.
const MAX_TEXT: usize = 4 * teams_proto::chat::MAX_CONTENT;

/// Holds the quotes', links' and mentions' rows to [`MAX_TEXT`] together. A quote's text is cut; a row whose other
/// fields do not fit is left out, and a link or a mention is left out whole, as a part of a URL or an MRI is wrong.
fn clip_rows(parts: &mut TextParts) {
    let mut room = Room::new(MAX_TEXT);
    let before = (parts.quotes.len(), parts.hyperlinks.len(), parts.mentions.len());
    let mut cut = false;
    parts.quotes.retain_mut(|quote| {
        let fields =
            [&quote.message, &quote.sender, &quote.sender_name].map(|field| field.as_ref().map_or(0, String::len));
        room.take(fields.iter().sum()) && {
            cut |= room.clip(&mut quote.text);
            true
        }
    });
    parts.hyperlinks.retain_mut(|link| {
        room.take(link.url.len()) && {
            cut |= room.clip(&mut link.text);
            true
        }
    });
    parts.mentions.retain(|mention| {
        let kind = mention.kind.as_ref().map_or(0, String::len);
        room.take(mention.name.len() + mention.mri.as_ref().map_or(0, String::len) + kind)
    });
    let after = (parts.quotes.len(), parts.hyperlinks.len(), parts.mentions.len());
    parts.truncated |= cut || before != after;
}

/// The bytes that the rows can still hold; once a row does not fit, no later row is kept, so that the rows kept are
/// the first part.
struct Room {
    left: usize,
    full: bool,
}

impl Room {
    fn new(left: usize) -> Self {
        Self { left, full: false }
    }

    /// Takes `len` bytes when they fit and no earlier row was cut or left out.
    fn take(&mut self, len: usize) -> bool {
        self.full |= len > self.left;
        if !self.full {
            self.left -= len;
        }
        !self.full
    }

    /// Takes `text`, cut to what is left; tells whether it was cut.
    fn clip(&mut self, text: &mut String) -> bool {
        let cut = text.len() > self.left;
        if cut {
            clip(text, self.left);
            self.full = true;
        }
        self.left -= text.len();
        cut
    }
}

/// Cuts `text` to at most `max` bytes, at a character's boundary.
fn clip(text: &mut String, max: usize) {
    text.truncate(text.floor_char_boundary(max));
}

/// A forward's origin as the wire gives it, the original's sender named `name` when known.
fn origin(forwarded: &Forwarded, name: Option<&str>) -> ForwardedRow {
    ForwardedRow {
        sender: forwarded.sender.clone(),
        sender_name: name.map(str::to_owned),
        at: forwarded.sent_time_ms(),
        chat: forwarded.thread_id.clone(),
        message: forwarded.message_id.clone(),
    }
}

struct Writer<'a> {
    mentions: &'a [Mention],
    /// Writes a quote's own text only: the quotes in it are left out, as each is a row of its own.
    own_only: bool,
    /// The first forward's header names the origin; the view draws a header on the first forward card only.
    origin_named: bool,
    parts: TextParts,
}

impl Writer<'_> {
    /// Writes `nodes` to `out`; `quoted` inside a reply's quote or a forward, whose mentions are another message's.
    fn walk(&mut self, nodes: &[Node], out: &mut String, quoted: bool) {
        for node in nodes {
            match node {
                Node::Text { text, .. } => out.push_str(text),
                Node::Break => out.push('\n'),
                Node::Mention { item_id, text } => {
                    out.push('@');
                    out.push_str(&self.mention(item_id, text, quoted));
                }
                Node::Paragraph(children) | Node::Heading { children, .. } | Node::Indented { children, .. } => {
                    new_line(out);
                    self.walk(children, out, quoted);
                    out.push('\n');
                }
                Node::Span { children, .. } => self.walk(children, out, quoted),
                Node::Link { href, children } => self.link(href, children, out, quoted),
                Node::Rule => new_line(out),
                Node::Image(image) => out.push_str(image.alt.as_deref().unwrap_or_default()),
                Node::Sticker(sticker) => out.push_str(sticker.label.as_deref().unwrap_or_default()),
                Node::Quote(quote) => self.quote(quote, out, quoted),
                Node::Code(code) => code_block(code, out),
                Node::List(list) => self.list(list, out, quoted),
                Node::Table(table) => self.table(table, out, quoted),
            }
        }
    }

    /// A list's items, each after its mark, a nested list indented under its item's text.
    fn list(&mut self, list: &List, out: &mut String, quoted: bool) {
        new_line(out);
        for (number, item) in (list.start..).zip(&list.items) {
            let mut text = String::new();
            self.walk(item, &mut text, quoted);
            let mark = if list.ordered {
                format!("{number}. ")
            } else {
                "- ".to_owned()
            };
            push_hanging(out, &mark, text.trim_end_matches('\n'));
        }
    }

    /// The name that mention `item_id` shows (Teams' own for a mention of everyone), recorded with whom it names.
    fn mention(&mut self, item_id: &str, text: &str, quoted: bool) -> String {
        let listed = (!quoted)
            .then(|| self.mentions.iter().find(|mention| mention.item_id == item_id))
            .flatten();
        let name = match listed {
            Some(mention) if mention.kind == MentionKind::Everyone => EVERYONE_MENTION_NAME.to_owned(),
            _ => text.to_owned(),
        };
        if !quoted {
            self.parts.mentions.push(MentionRow {
                name: name.clone(),
                mri: listed.and_then(|mention| mention.mri.clone()),
                kind: listed
                    .map(|mention| mention.kind.as_str().to_owned())
                    .filter(|kind| !kind.is_empty()),
            });
        }
        name
    }

    fn link(&mut self, href: &str, children: &[Node], out: &mut String, quoted: bool) {
        let mut text = String::new();
        self.walk(children, &mut text, quoted);
        let shown = text.trim();
        if shown.is_empty() {
            out.push_str(href);
        } else if shows_url(shown, href) {
            out.push_str(&text);
        } else {
            out.push_str(&text);
            out.push_str(" (");
            out.push_str(href);
            out.push(')');
        }
        self.parts.hyperlinks.push(HyperlinkRow {
            text: shown.to_owned(),
            url: href.to_owned(),
        });
    }

    /// A quote as a block of `> ` lines under a line that names whose words they are.
    fn quote(&mut self, quote: &Quote, out: &mut String, quoted: bool) {
        if self.own_only {
            return;
        }
        let quoted = quoted || quote.forward || quote.message_id.is_some();
        // the outer forward's header comes first: it names the origin
        let forward_header = quote.forward.then(|| self.forward_header());
        let mut body = String::new();
        self.walk(&quote.body, &mut body, quoted);
        let body = body.trim_end_matches('\n');
        let header = if let Some(header) = forward_header {
            Some(header)
        } else {
            self.parts.quotes.push(QuoteRow {
                message: quote.message_id.clone(),
                sender: quote.sender.clone(),
                sender_name: quote.sender_name.clone(),
                text: self.own_text(&quote.body, quoted),
            });
            quote
                .sender_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .or(quote.sender.as_deref())
                .map(|name| format!("{name} wrote:"))
        };
        new_line(out);
        for line in header.as_deref().into_iter().chain(body.split('\n')) {
            out.push('>');
            if !line.is_empty() {
                out.push(' ');
                out.push_str(line);
            }
            out.push('\n');
        }
    }

    /// The first forward's header names the message's origin; a later one, a forward of a forward, names none.
    fn forward_header(&mut self) -> String {
        let from = (!self.origin_named)
            .then_some(self.parts.forwarded.as_ref())
            .flatten()
            .and_then(|origin| origin.sender_name.clone().or_else(|| origin.sender.clone()));
        self.origin_named = true;
        from.map_or_else(|| "Forwarded:".to_owned(), |from| format!("Forwarded from {from}:"))
    }

    /// The text of a quote's `body` without the quotes in it, so that a row's size does not grow with their depth.
    fn own_text(&self, body: &[Node], quoted: bool) -> String {
        let mut own = Writer {
            mentions: self.mentions,
            own_only: true,
            origin_named: true,
            parts: TextParts::default(),
        };
        let mut text = String::new();
        own.walk(body, &mut text, quoted);
        text.trim_end_matches('\n').to_owned()
    }

    /// A table as `| a | b |` rows, a header row followed by a `| --- |` rule.
    fn table(&mut self, table: &Table, out: &mut String, quoted: bool) {
        new_line(out);
        for (index, row) in table.rows.iter().enumerate() {
            out.push('|');
            for cell in row {
                let mut text = String::new();
                self.walk(&cell.nodes, &mut text, quoted);
                let text = text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .replace('|', "\\|");
                out.push(' ');
                out.push_str(&text);
                out.push_str(" |");
            }
            out.push('\n');
            if index == 0 && table.rows.len() > 1 && !row.is_empty() && row.iter().all(|cell| cell.header) {
                out.push('|');
                out.push_str(&" --- |".repeat(row.len()));
                out.push('\n');
            }
        }
    }
}

/// A block of code in a fence that names its language.
fn code_block(code: &Code, out: &mut String) {
    new_line(out);
    out.push_str("```");
    out.push_str(code.language.as_deref().unwrap_or_default());
    out.push('\n');
    out.push_str(&code.text());
    new_line(out);
    out.push_str("```\n");
}

/// Whether a link's text `shown` is its URL `href` already (a mail link's address too).
fn shows_url(shown: &str, href: &str) -> bool {
    let bare = |url: &str| url.trim_end_matches('/').to_owned();
    bare(shown) == bare(href) || href.strip_prefix("mailto:") == Some(shown)
}

/// Starts a new line in `out`, unless it is empty or at a line's start.
fn new_line(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// `text` after `mark`, its next lines indented under the first's text.
fn push_hanging(out: &mut String, mark: &str, text: &str) {
    let indent = " ".repeat(mark.chars().count());
    for (index, line) in text.split('\n').enumerate() {
        if index == 0 {
            out.push_str(mark);
        } else if !line.is_empty() {
            out.push_str(&indent);
        }
        out.push_str(line);
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(html: &str) -> Marked {
        marked(&parse_html(html), &[], None)
    }

    #[test]
    fn a_reply_quote_is_a_marked_block_that_names_its_sender() {
        let html = concat!(
            r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Reply" itemid="1700000000000">"#,
            r#"<strong itemprop="mri" itemid="8:orgid:aaaa">Ann Example</strong>"#,
            r#"<span itemprop="time" itemid="1700000000000"></span>"#,
            r#"<p itemprop="preview">the quoted words</p></blockquote><p>my answer</p>"#,
        );
        let marked = text(html);
        assert_eq!(marked.text, "> Ann Example wrote:\n> the quoted words\nmy answer");
        assert_eq!(
            marked.parts.quotes,
            vec![QuoteRow {
                message: Some("1700000000000".to_owned()),
                sender: Some("8:orgid:aaaa".to_owned()),
                sender_name: Some("Ann Example".to_owned()),
                text: "the quoted words".to_owned(),
            }]
        );
    }

    #[test]
    fn a_plain_quote_has_no_header() {
        let marked = text("<blockquote><p>one</p><p></p><p>two</p></blockquote>");
        assert_eq!(marked.text, "> one\n>\n> two");
        assert_eq!(marked.parts.quotes.len(), 1);
    }

    #[test]
    fn a_link_shows_its_url_when_its_text_is_not_the_url() {
        let marked = text(concat!(
            r#"<p><a href="https://example.com/doc">the doc</a> and "#,
            r#"<a href="https://example.com/">https://example.com</a> and "#,
            r#"<a href="mailto:a@example.com">a@example.com</a></p>"#,
        ));
        assert_eq!(
            marked.text,
            "the doc (https://example.com/doc) and https://example.com and a@example.com"
        );
        assert_eq!(marked.parts.hyperlinks.len(), 3);
        assert_eq!(marked.parts.hyperlinks[0].url, "https://example.com/doc");
        assert_eq!(marked.parts.hyperlinks[0].text, "the doc");
    }

    #[test]
    fn a_link_with_no_text_is_its_url() {
        let marked = marked(
            &RichText {
                nodes: vec![Node::Link {
                    href: "https://example.com/x".to_owned(),
                    children: Vec::new(),
                }],
                truncated: false,
            },
            &[],
            None,
        );
        assert_eq!(marked.text, "https://example.com/x");
    }

    #[test]
    fn lists_have_marks_and_nest() {
        let marked = text(concat!(
            "<ul><li>one<ul><li>inner</li></ul></li><li>two</li></ul>",
            r#"<ol start="3"><li>three</li><li>four<br>more</li></ol>"#,
        ));
        assert_eq!(marked.text, "- one\n  - inner\n- two\n3. three\n4. four\n   more");
    }

    #[test]
    fn a_table_keeps_its_rows_and_cells() {
        let marked = text(concat!(
            "<table><tr><th>name</th><th>state</th></tr>",
            "<tr><td>a|b</td><td>up\nnow</td></tr></table>",
        ));
        assert_eq!(marked.text, "| name | state |\n| --- | --- |\n| a\\|b | up now |");
    }

    #[test]
    fn a_table_with_no_header_row_has_no_rule() {
        assert_eq!(text("<table><tr><td>a</td><td>b</td></tr></table>").text, "| a | b |");
    }

    #[test]
    fn a_code_block_is_fenced() {
        let marked = text(concat!(
            r#"<p>see</p><pre class="language-json" itemid="codeBlockEditor-1">"#,
            r#"<code>{"a": 1}</code></pre><p>end</p>"#,
        ));
        assert_eq!(marked.text, "see\n```json\n{\"a\": 1}\n```\nend");
    }

    #[test]
    fn a_mention_names_its_mri_and_everyone_is_teams_word() {
        let html = concat!(
            r#"<p><span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="0">Bo</span> "#,
            r#"<span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="1">Alle</span> "#,
            r#"<span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="9">Cy</span></p>"#,
        );
        let properties = r#"{"mentions":[
            {"itemid":"0","mri":"8:orgid:bbbb","mentionType":"person","displayName":"Bo"},
            {"itemid":"1","mri":"19:chat@thread.v2","mentionType":"everyone","displayName":"Alle"}]}"#;
        let mentions = read_mentions(Some(properties));
        let marked = marked(&parse_html(html), &mentions, None);
        assert_eq!(marked.text, "@Bo @Everyone @Cy");
        assert_eq!(
            marked.parts.mentions,
            vec![
                MentionRow {
                    name: "Bo".to_owned(),
                    mri: Some("8:orgid:bbbb".to_owned()),
                    kind: Some("person".to_owned()),
                },
                MentionRow {
                    name: "Everyone".to_owned(),
                    mri: Some("19:chat@thread.v2".to_owned()),
                    kind: Some("everyone".to_owned()),
                },
                MentionRow {
                    name: "Cy".to_owned(),
                    mri: None,
                    kind: None,
                },
            ]
        );
    }

    #[test]
    fn a_mention_in_a_reply_quote_is_not_the_message_s_own() {
        let html = concat!(
            r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Reply" itemid="5">"#,
            r#"<p itemprop="preview"><span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="0">"#,
            r#"Bo</span> hi</p></blockquote>"#,
        );
        let marked = text(html);
        assert_eq!(marked.text, "> @Bo hi");
        assert!(marked.parts.mentions.is_empty());
    }

    #[test]
    fn a_forward_names_its_origin() {
        let html = concat!(
            r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Forward" itemid="0">"#,
            r#"<p>the original words</p></blockquote>"#,
        );
        let properties = r#"{"originalMessageContext":{"originalSender":"8:orgid:cccc",
            "originalSentTime":"2026-11-20T09:00:00.000Z","messageId":"1763629200000",
            "originalThreadId":"19:abc@thread.v2","threadType":"chat"}}"#;
        let forwarded = forwarded_from(Some(properties));
        let origin = forwarded.map(|forwarded| super::origin(&forwarded, Some("Cy Example")));
        let marked = marked(&parse_html(html), &[], origin);
        assert_eq!(marked.text, "> Forwarded from Cy Example:\n> the original words");
        assert_eq!(
            marked.parts.forwarded,
            Some(ForwardedRow {
                sender: Some("8:orgid:cccc".to_owned()),
                sender_name: Some("Cy Example".to_owned()),
                at: Some(1_795_165_200_000),
                chat: Some("19:abc@thread.v2".to_owned()),
                message: Some("1763629200000".to_owned()),
            })
        );
        assert!(marked.parts.quotes.is_empty());
    }

    #[test]
    fn a_forward_with_no_name_or_origin_says_what_it_knows() {
        let html = r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Forward"><p>w</p></blockquote>"#;
        assert_eq!(text(html).text, "> Forwarded:\n> w");
        let origin = ForwardedRow {
            sender: Some("8:orgid:cccc".to_owned()),
            ..ForwardedRow::default()
        };
        assert_eq!(
            marked(&parse_html(html), &[], Some(origin)).text,
            "> Forwarded from 8:orgid:cccc:\n> w"
        );
    }

    #[test]
    fn only_the_outer_forward_of_a_forward_names_the_origin() {
        let forward = r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Forward">"#;
        let html = format!("{forward}{forward}<p>w</p></blockquote></blockquote>");
        let origin = ForwardedRow {
            sender_name: Some("Cy Example".to_owned()),
            ..ForwardedRow::default()
        };
        assert_eq!(
            marked(&parse_html(&html), &[], Some(origin)).text,
            "> Forwarded from Cy Example:\n> > Forwarded:\n> > w"
        );
    }

    #[test]
    fn a_mention_in_a_forward_is_the_original_s() {
        let html = concat!(
            r#"<blockquote itemscope="" itemtype="http://schema.skype.com/Forward">"#,
            r#"<p><span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="0">Bo</span> look</p>"#,
            r#"</blockquote>"#,
        );
        let mentions = read_mentions(Some(
            r#"{"mentions":[{"itemid":"0","mri":"8:orgid:bbbb","mentionType":"person"}]}"#,
        ));
        let marked = marked(&parse_html(html), &mentions, None);
        assert_eq!(marked.text, "> Forwarded:\n> @Bo look");
        assert!(marked.parts.mentions.is_empty());
    }

    #[test]
    fn a_cut_message_ends_with_the_mark() {
        let marked = text(&format!("<p>{}</p>", "x".repeat(teams_proto::chat::MAX_CONTENT + 10)));
        assert!(marked.parts.truncated);
        assert!(
            marked.text.ends_with(&format!("\n{CUT_MARK}")),
            "{}",
            &marked.text[marked.text.len() - 80..]
        );
    }

    #[test]
    fn deep_lists_in_a_linked_quote_stay_in_their_bounds() {
        let depth = 14;
        let html = format!(
            r#"<a href="https://example.com/"><blockquote>{}<pre><code>{}</code></pre>{}</blockquote></a>"#,
            r#"<ol start="1000000"><li>"#.repeat(depth),
            "x\n".repeat(9000),
            "</li></ol>".repeat(depth),
        );
        let marked = text(&html);
        assert!(marked.parts.truncated, "{}", marked.text.len());
        assert!(
            marked.text.len() <= MAX_TEXT + CUT_MARK.len() + 1,
            "{}",
            marked.text.len()
        );
        assert!(marked.text.ends_with(&format!("\n{CUT_MARK}")));
        let rows: usize = marked.parts.quotes.iter().map(|quote| quote.text.len()).sum::<usize>()
            + marked
                .parts
                .hyperlinks
                .iter()
                .map(|link| link.text.len())
                .sum::<usize>();
        assert!(rows <= MAX_TEXT, "{rows}");
    }

    #[test]
    fn a_row_is_cut_at_a_character_s_boundary() {
        let mut parts = TextParts {
            quotes: vec![QuoteRow {
                text: "é".repeat(MAX_TEXT),
                ..QuoteRow::default()
            }],
            hyperlinks: vec![HyperlinkRow {
                text: "more".to_owned(),
                url: "https://example.com/".to_owned(),
            }],
            ..TextParts::default()
        };
        clip_rows(&mut parts);
        assert!(parts.truncated);
        assert_eq!(parts.quotes[0].text.len(), MAX_TEXT);
        assert!(parts.hyperlinks.is_empty());
    }

    #[test]
    fn the_rows_kept_are_the_first_part() {
        let link = |url: &str| HyperlinkRow {
            text: String::new(),
            url: url.to_owned(),
        };
        let mut parts = TextParts {
            hyperlinks: vec![link(&"a".repeat(MAX_TEXT - 10)), link(&"b".repeat(20)), link("c")],
            mentions: vec![MentionRow::default()],
            ..TextParts::default()
        };
        clip_rows(&mut parts);
        assert!(parts.truncated);
        assert_eq!(parts.hyperlinks.len(), 1);
        assert!(parts.mentions.is_empty());
    }

    fn rows_len(parts: &TextParts) -> usize {
        let quotes = parts.quotes.iter().map(|quote| quote.text.len());
        let links = parts.hyperlinks.iter().map(|link| link.text.len() + link.url.len());
        let mentions = parts.mentions.iter().map(|mention| {
            mention.name.len()
                + mention.mri.as_ref().map_or(0, String::len)
                + mention.kind.as_ref().map_or(0, String::len)
        });
        quotes.chain(links).chain(mentions).sum()
    }

    #[test]
    fn rows_past_the_limit_cut_a_short_text_with_the_mark() {
        let span = r#"<span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="0">x</span> "#;
        let html = format!("<p>{}</p>", span.repeat(700));
        let mri = format!("8:orgid:{}", "a".repeat(1000));
        let mentions = read_mentions(Some(&format!(
            r#"{{"mentions":[{{"itemid":"0","mri":"{mri}","mentionType":"person"}}]}}"#
        )));
        let marked = marked(&parse_html(&html), &mentions, None);
        assert!(marked.text.len() < MAX_TEXT, "{}", marked.text.len());
        assert!(marked.parts.truncated);
        assert!(marked.text.ends_with(&format!("\n{CUT_MARK}")));
        assert!(rows_len(&marked.parts) <= MAX_TEXT);
        assert!(
            marked
                .parts
                .mentions
                .iter()
                .all(|mention| mention.mri.as_deref() == Some(mri.as_str()))
        );
    }

    #[test]
    fn a_long_link_made_again_in_each_paragraph_stays_in_the_limit() {
        let href = format!("https://example.com/{}", "a".repeat(4096));
        let html = format!(r#"<p><a href="{href}">t{}"#, "<p>t".repeat(10_000));
        let marked = text(&html);
        assert!(marked.parts.truncated);
        assert!(!marked.parts.hyperlinks.is_empty());
        assert!(marked.parts.hyperlinks.iter().all(|link| link.url == href));
        assert!(rows_len(&marked.parts) <= MAX_TEXT, "{}", rows_len(&marked.parts));
    }

    #[test]
    fn the_rest_reads_as_the_plain_text() {
        let marked = text(r#"<h1>title</h1><p>a<br>b</p><hr><p><img alt="pic" src="https://example.com/p.png">"#);
        assert_eq!(marked.text, "title\na\nb\npic");
        assert_eq!(marked.parts, TextParts::default());
    }

    #[test]
    fn a_mention_in_a_plain_quote_is_the_message_s_own() {
        let html = concat!(
            r#"<blockquote><p><span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="0">"#,
            r#"Alle</span> hi</p></blockquote>"#,
        );
        let mentions = read_mentions(Some(
            r#"{"mentions":[{"itemid":"0","mri":"19:chat@thread.v2","mentionType":"everyone"}]}"#,
        ));
        let marked = marked(&parse_html(html), &mentions, None);
        assert_eq!(marked.text, "> @Everyone hi");
        assert_eq!(marked.parts.mentions[0].mri.as_deref(), Some("19:chat@thread.v2"));
    }

    #[test]
    fn a_quote_s_row_keeps_its_own_text_and_not_the_quotes_in_it() {
        let depth = 30;
        let code = format!("<pre><code>{}</code></pre>", "line\n".repeat(2000));
        let html = format!(
            "{}{code}{}",
            "<blockquote><p>level</p>".repeat(depth),
            "</blockquote>".repeat(depth)
        );
        let marked = text(&html);
        assert_eq!(marked.parts.quotes.len(), depth);
        let (innermost, outer) = marked.parts.quotes.split_first().expect("the quotes");
        assert!(
            innermost.text.starts_with("level\n```\nline\n"),
            "{}",
            &innermost.text[..40]
        );
        for quote in outer {
            assert_eq!(quote.text, "level");
        }
        let rows: usize = marked.parts.quotes.iter().map(|quote| quote.text.len()).sum();
        assert!(rows < 2 * code.len(), "{rows}");
    }

    #[test]
    fn of_message_reads_the_content_and_the_properties() {
        let message = Message {
            conversation_id: "19:chat@thread.v2".to_owned(),
            id: "1".to_owned(),
            version: 1,
            client_message_id: None,
            sender: None,
            sender_name: None,
            message_type: "RichText/Html".to_owned(),
            content: r#"<p><span itemscope="" itemtype="http://schema.skype.com/Mention" itemid="0">Bo</span></p>"#
                .to_owned(),
            properties: Some(r#"{"mentions":[{"itemid":"0","mri":"8:orgid:bbbb","mentionType":"person"}]}"#.to_owned()),
            arrival_time: 1,
            compose_time: None,
            edit_time: None,
            delete_time: None,
        };
        let marked = of_message(&message, None);
        assert_eq!(marked.text, "@Bo");
        assert_eq!(marked.parts.mentions[0].mri.as_deref(), Some("8:orgid:bbbb"));
    }
}
