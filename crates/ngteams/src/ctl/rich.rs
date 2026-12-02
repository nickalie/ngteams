//! The text of a `send` or an `edit` made into the editor's document, which the compose box's own path makes into the
//! message's text ([`compose::message_of`]): its HTML, its mentions and its length limit are the box's.
//!
//! - **Plain** text: each line a paragraph ([`compose::plain_doc`]), as before.
//! - **Markdown** ([`markdown_doc`]): each format becomes the block or the mark the box's format bar makes. A heading
//!   is level 3 at most, as the box makes no other. A block of code drops its language, as the box writes
//!   `plaintext`. HTML in the markdown stays text. A line break in a paragraph stays one, as Shift+Enter in the box.
//! - **Mentions** ([`place`]): each `@<name>` outside code and links becomes a mention atom of the person, shown as
//!   `<name>`, as the box's picker puts one. A mention takes only a person the box offers (the chat's other members,
//!   a standard channel's team) and, in a group chat, Everyone ([`compose::try_candidates`], [`compose::offered`]),
//!   not a bot that the box can also offer. A mention that the text does not hold, with an empty name, or of someone
//!   else, is refused: the text never goes out without it.

use gpui::BackgroundExecutor;
use pulldown_cmark::{Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use teams_ctl::protocol::{CtlError, EVERYONE, ErrorCode, Mention};
use teams_proto::chat::{Marks, MessageText, Node};
use teams_ui::Core;
use teams_ui::compose::{self, Candidate};
use teams_ui::editor::doc::{Attrs, Block, Doc, Kind, MAX_INDENT, Run};

use super::address::engine_error;
use super::writes::person_mri;

/// The highest heading the compose box makes.
const TOP_HEADING: u8 = 3;

/// The text of a `send` or an `edit`, as its request gives it.
pub struct Rich<'a> {
    pub text: &'a str,
    pub markdown: bool,
    pub mentions: &'a [Mention],
}

/// `rich`'s text as a message's text after `quotes`, for `conversation`, as the compose box makes it (see the module
/// docs). The names of the people offered are waited for as the box's picker waits ([`compose::NAME_WAIT`]).
///
/// # Errors
/// [`ErrorCode::BadRequest`]: the text shows nothing, `teams-proto` refuses it, a mention is not of someone the
/// box offers (or Everyone in a group chat), its name is empty, or the text holds no `@<name>` of it; the engine's.
pub async fn message_text(
    core: &dyn Core,
    conversation: &str,
    rich: &Rich<'_>,
    quotes: &[Node],
    executor: &BackgroundExecutor,
) -> Result<MessageText, CtlError> {
    let mut doc = if rich.markdown {
        markdown_doc(rich.text)
    } else {
        compose::plain_doc(rich.text)
    };
    let mentions = rich.mentions;
    if !mentions.is_empty() {
        let offered = compose::try_candidates(core, teams_proto::stored_conversation(conversation), executor)
            .await
            .map_err(|error| engine_error(&error))?;
        let mut named = Vec::with_capacity(mentions.len());
        for mention in mentions {
            named.push(mentioned(core, conversation, &offered, mention).await?);
        }
        named.sort();
        named.dedup();
        // a longer name first, so `@Ann Lee` is not taken as `@Ann`
        named.sort_by_key(|(_, name)| std::cmp::Reverse(name.len()));
        for (mri, name) in &named {
            if !place(&mut doc, mri, name) {
                return Err(CtlError::new(
                    ErrorCode::BadRequest,
                    format!(
                        "the text holds no @{name} outside code and links: write it where the mention of {mri} goes"
                    ),
                ));
            }
        }
    }
    built(compose::message_of(&doc, quotes))
}

fn built(text: Result<Option<MessageText>, teams_proto::chat::ComposeError>) -> Result<MessageText, CtlError> {
    match text {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(CtlError::new(
            ErrorCode::BadRequest,
            "the text is empty: nothing to send",
        )),
        Err(error) => Err(CtlError::new(
            ErrorCode::BadRequest,
            format!("Teams doesn't take that text: {error}"),
        )),
    }
}

/// The MRI `mention` names and the name it shows, from the people `offered` in `conversation` (see the module docs).
async fn mentioned(
    core: &dyn Core,
    conversation: &str,
    offered: &[Candidate],
    mention: &Mention,
) -> Result<(String, String), CtlError> {
    let candidate = if mention.who.eq_ignore_ascii_case(EVERYONE) {
        let chat = teams_proto::stored_conversation(conversation);
        compose::offered(chat, offered, "")
            .into_iter()
            .find(Candidate::is_everyone)
            .ok_or_else(|| {
                CtlError::new(
                    ErrorCode::BadRequest,
                    format!(
                        "only a group chat of fewer than {} people offers everyone",
                        compose::EVERYONE_MAX_MEMBERS
                    ),
                )
            })?
    } else {
        let mri = person_mri(core, &mention.who).await?;
        offered
            .iter()
            .find(|candidate| candidate.mri == mri.as_str())
            .cloned()
            .ok_or_else(|| {
                CtlError::new(
                    ErrorCode::BadRequest,
                    format!(
                        "{} isn't someone to mention here: a mention takes only the chat's other members \
                         (`ngteamsctl members`) or, in a standard channel, a person of its team, not a bot",
                        mention.who
                    ),
                )
            })?
    };
    let name = mention.name.clone().unwrap_or_else(|| candidate.name.to_string());
    if name.trim().is_empty() {
        return Err(CtlError::new(
            ErrorCode::BadRequest,
            format!(
                "the mention of {} has an empty name: give it one (`<who>=<name>`)",
                mention.who
            ),
        ));
    }
    Ok((candidate.mri, name))
}

/// `text` read as markdown, as the editor's document (see the module docs).
#[must_use]
pub fn markdown_doc(text: &str) -> Doc {
    let mut builder = Builder::default();
    for event in Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH) {
        builder.event(event);
    }
    builder.finish()
}

/// The document as the markdown's events build it.
#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    /// The runs of the block that is open.
    runs: Vec<Run>,
    heading: Option<u8>,
    marks: Marks,
    link: Option<String>,
    /// The open images, the innermost last.
    images: Vec<Image>,
    /// The kinds of the lists that are open, the innermost last.
    lists: Vec<Kind>,
    quotes: usize,
    /// The text of the block of code that is open.
    code: Option<String>,
    /// Whether the open list item had a paragraph: the next one starts on a new line of it.
    item_paragraph: bool,
}

/// An image that is open in the markdown.
struct Image {
    address: String,
    /// The link that the image is in, if any: that link, else the address, links its text.
    outer: Option<String>,
    /// Whether it showed text: one without it shows its address.
    shown: bool,
}

impl Builder {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text),
            Event::Code(text) => self.push(&text, self.marks.with(Marks::CODE)),
            Event::Html(text) | Event::InlineHtml(text) => self.push(&text, self.marks),
            Event::SoftBreak | Event::HardBreak => self.push("\n", self.marks),
            Event::Rule => {
                self.flush();
                self.blocks.push(Block::new(Kind::Rule, 0, Vec::new()));
            }
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph if !self.lists.is_empty() && self.item_paragraph => self.push("\n", Marks::NONE),
            Tag::Heading { level, .. } => self.heading = Some(heading(level)),
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes += 1;
            }
            Tag::CodeBlock(_) => {
                self.flush();
                self.code = Some(String::new());
            }
            Tag::List(start) => {
                self.flush();
                self.lists
                    .push(if start.is_some() { Kind::Numbered } else { Kind::Bullet });
            }
            Tag::Item => self.item_paragraph = false,
            Tag::Emphasis => self.marks = self.marks.with(Marks::ITALIC),
            Tag::Strong => self.marks = self.marks.with(Marks::BOLD),
            Tag::Strikethrough => self.marks = self.marks.with(Marks::STRIKE),
            Tag::Link {
                link_type: LinkType::Email,
                dest_url,
                ..
            } => self.link = Some(format!("mailto:{dest_url}")),
            Tag::Link { dest_url, .. } => self.link = Some(dest_url.into_string()),
            Tag::Image { dest_url, .. } => {
                let address = dest_url.into_string();
                let outer = self.link.clone();
                self.link = Some(outer.clone().unwrap_or_else(|| address.clone()));
                self.images.push(Image {
                    address,
                    outer,
                    shown: false,
                });
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph if !self.lists.is_empty() => self.item_paragraph = true,
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::HtmlBlock => self.flush(),
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                let text = self.code.take().unwrap_or_default();
                let text = text.strip_suffix('\n').unwrap_or(&text);
                self.blocks
                    .push(Block::new(Kind::Code, 0, vec![Run::new(text, Attrs::default())]));
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Emphasis => self.marks = self.marks.without(Marks::ITALIC),
            TagEnd::Strong => self.marks = self.marks.without(Marks::BOLD),
            TagEnd::Strikethrough => self.marks = self.marks.without(Marks::STRIKE),
            TagEnd::Link => {
                self.link = self
                    .images
                    .last()
                    .map(|image| image.outer.clone().unwrap_or_else(|| image.address.clone()));
            }
            TagEnd::Image => {
                if let Some(image) = self.images.pop() {
                    if !image.shown {
                        self.push(&image.address, self.marks);
                    }
                    self.link = image.outer;
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(code) = &mut self.code {
            code.push_str(text);
        } else {
            self.push(text, self.marks);
        }
    }

    fn push(&mut self, text: &str, marks: Marks) {
        for image in &mut self.images {
            image.shown = true;
        }
        let attrs = Attrs {
            marks,
            link: self.link.clone(),
            ..Attrs::default()
        };
        self.runs.push(Run::new(text, attrs));
    }

    /// Ends the open block, if it holds anything: a quote's line, a list's item, a heading or a paragraph.
    fn flush(&mut self) {
        let heading = self.heading.take();
        if self.runs.is_empty() {
            return;
        }
        let mut runs = std::mem::take(&mut self.runs);
        // an HTML block's last line ends in its line break
        if let Some(last) = runs.last_mut() {
            last.text.truncate(last.text.trim_end_matches('\n').len());
        }
        let depth = self.lists.len().saturating_sub(1);
        let (kind, indent) = match (self.quotes, self.lists.last(), heading) {
            (1.., _, _) => (Kind::Quote, 0),
            (0, Some(list), _) => (*list, u8::try_from(depth).unwrap_or(MAX_INDENT).min(MAX_INDENT)),
            (0, None, Some(level)) => (Kind::Heading(level), 0),
            (0, None, None) => (Kind::Paragraph, 0),
        };
        self.blocks.push(Block::new(kind, indent, runs));
    }

    fn finish(mut self) -> Doc {
        self.flush();
        if self.blocks.is_empty() {
            return Doc::default();
        }
        Doc::new(self.blocks)
    }
}

fn heading(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        _ => TOP_HEADING,
    }
}

/// Puts a mention of `mri`, shown as `name`, at each `@<name>` in `doc` outside code, links and other mentions; a
/// name that goes on in a letter or a digit is not it. Whether it put one.
fn place(doc: &mut Doc, mri: &str, name: &str) -> bool {
    let tag = format!("@{name}");
    let mut placed = false;
    for block in doc.blocks.iter_mut().filter(|block| block.kind != Kind::Code) {
        let mut runs = Vec::with_capacity(block.runs.len());
        for run in std::mem::take(&mut block.runs) {
            if run.attrs.mention.is_some() || run.attrs.link.is_some() || run.attrs.marks.contains(Marks::CODE) {
                runs.push(run);
                continue;
            }
            placed |= split(&run, &tag, mri, name, &mut runs);
        }
        block.runs = runs;
        block.normalize();
    }
    placed
}

/// `run` into `into`, each `tag` in it a mention of `mri` shown as `name`. Whether it held one.
fn split(run: &Run, tag: &str, mri: &str, name: &str, into: &mut Vec<Run>) -> bool {
    let mut rest = run.text.as_str();
    let mut placed = false;
    while let Some(at) = whole(rest, tag) {
        into.push(Run::new(&rest[..at], run.attrs.clone()));
        let mention = Attrs {
            mention: Some(mri.to_owned()),
            ..run.attrs.clone()
        };
        into.push(Run::new(name, mention));
        rest = &rest[at + tag.len()..];
        placed = true;
    }
    into.push(Run::new(rest, run.attrs.clone()));
    placed
}

/// Where `tag` first stands in `text` as a whole: not followed by a letter or a digit.
fn whole(text: &str, tag: &str) -> Option<usize> {
    text.match_indices(tag)
        .find(|(at, _)| !text[at + tag.len()..].chars().next().is_some_and(char::is_alphanumeric))
        .map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use teams_core::sync::Synced;
    use teams_core::{
        Action, Availability, CalendarEvent, CallAction, CallId, CatchUpReport, ChatListing, EngineError, FileStream,
        Person, PictureBytes, Reply, Strip, Transient, TransientSent,
    };
    use teams_store::{
        Conversation, Member, Message, MessagePage, OutboxEntry, PageCursor, Reaction, ReadHorizon, SearchHit, Team,
    };

    use teams_proto::Mri;

    use super::*;

    const GROUP: &str = "19:made-up-group@thread.v2";
    const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";
    const BEA: &str = "8:orgid:00000000-0000-4000-8000-00000000000b";
    const NAMELESS: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";
    const UNREAD: &str = "8:orgid:00000000-0000-4000-8000-00000000000d";
    /// A group chat that also has [`UNREAD`].
    const UNREAD_GROUP: &str = "19:made-up-unread@thread.v2";
    const OUTSIDER: &str = "8:orgid:00000000-0000-4000-8000-0000000000ff";
    const MENTION_0_BEA_LAB: &str = "<readonly class=\"skipProofing\" itemtype=\"http://schema.skype.com/Mention\" spellcheck=\"false\"><span itemtype=\"http://schema.skype.com/Mention\" itemscope itemid=\"0\">Bea Lab</span></readonly>";
    const MENTION_0_BEA: &str = "<readonly class=\"skipProofing\" itemtype=\"http://schema.skype.com/Mention\" spellcheck=\"false\"><span itemtype=\"http://schema.skype.com/Mention\" itemscope itemid=\"0\">Bea</span></readonly>";
    const MENTION_1_BEA_LAB: &str = "<readonly class=\"skipProofing\" itemtype=\"http://schema.skype.com/Mention\" spellcheck=\"false\"><span itemtype=\"http://schema.skype.com/Mention\" itemscope itemid=\"1\">Bea Lab</span></readonly>";
    const MENTION_1_ALL: &str = "<readonly class=\"skipProofing\" itemtype=\"http://schema.skype.com/Mention\" spellcheck=\"false\"><span itemtype=\"http://schema.skype.com/Mention\" itemscope itemid=\"1\">All</span></readonly>";

    /// An engine whose every chat has the account, Bea (named) and one person with no name; [`UNREAD_GROUP`] also has
    /// [`UNREAD`], whose person read fails.
    struct Roster;

    macro_rules! stopped {
        ($($name:ident($($arg:ty),*) -> $out:ty;)*) => {
            $(fn $name(&self, $(_: $arg),*) -> Reply<$out> {
                Reply::ready(Err(EngineError::Stopped))
            })*
        };
    }

    impl Core for Roster {
        fn me(&self) -> &str {
            ME
        }

        fn members(&self, conversation: String) -> Reply<Vec<Member>> {
            let unread = (conversation == UNREAD_GROUP).then_some(UNREAD);
            Reply::ready(Ok([ME, BEA, NAMELESS, "28:made-up-bot"]
                .into_iter()
                .chain(unread)
                .map(|mri| Member::new(mri, None))
                .collect()))
        }

        fn person(&self, mri: String) -> Reply<Person> {
            if mri == UNREAD {
                return Reply::ready(Err(EngineError::Stopped));
            }
            let name = (mri == BEA).then(|| "Bea Lab".to_owned());
            Reply::ready(Ok(Person {
                mri,
                name,
                from: None,
                picture: None,
                looking: false,
            }))
        }

        stopped! {
            write(Action) -> OutboxEntry;
            resend(i64) -> OutboxEntry;
            transient(Transient) -> TransientSent;
            own_availability(teams_core::OwnStatus) -> TransientSent;
            sync() -> CatchUpReport;
            load_older(String) -> Option<Synced>;
            conversations(usize) -> Vec<Conversation>;
            messages(String, Option<PageCursor>, usize) -> MessagePage;
            message(String, String) -> Option<Message>;
            reactions(String, String) -> Vec<Reaction>;
            unread_count(String) -> u64;
            presence(String) -> Availability;
            reaction_animation(String) -> Option<Strip>;
            message_picture(String) -> Option<PictureBytes>;
            file_thumbnail(String) -> Option<PictureBytes>;
            file_stream(String, u64, u64) -> FileStream;
            file_size(String) -> u64;
            recent_reactions(usize) -> Vec<String>;
            frequent_reactions(usize) -> Vec<String>;
            read_horizon(String) -> Option<ReadHorizon>;
            history_complete(String) -> Option<bool>;
            outbox_entry(i64) -> Option<OutboxEntry>;
            outbox_unsettled(String) -> Vec<OutboxEntry>;
            left_by_earlier_runs() -> Vec<OutboxEntry>;
            search(String, Vec<String>, usize) -> Vec<SearchHit>;
            teams() -> Option<Vec<Team>>;
            chat_listing() -> ChatListing;
            sync_conversation(String) -> Synced;
            reply_roots(String) -> Vec<(String, String)>;
            call(CallAction) -> CallId;
            calendar(i64, i64) -> Vec<CalendarEvent>;
            stored_calendar(i64, i64) -> Vec<CalendarEvent>;
        }
    }

    /// `work`'s output: everything [`Roster`] answers is ready at once.
    fn now<T>(work: impl Future<Output = T>) -> T {
        match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("the work waits on nothing ready"),
        }
    }

    fn mention(who: &str, name: Option<&str>) -> Mention {
        Mention {
            who: who.to_owned(),
            name: name.map(str::to_owned),
        }
    }

    fn text_of(
        core: &dyn Core,
        conversation: &str,
        text: &str,
        markdown: bool,
        mentions: &[Mention],
    ) -> Result<MessageText, CtlError> {
        let rich = Rich {
            text,
            markdown,
            mentions,
        };
        let executor = gpui::TestAppContext::single().executor();
        now(message_text(core, conversation, &rich, &[], &executor))
    }

    fn html(text: &str, markdown: bool, mentions: &[Mention]) -> Result<MessageText, CtlError> {
        text_of(&Roster, GROUP, text, markdown, mentions)
    }

    fn refused(text: &str, markdown: bool, mentions: &[Mention]) -> String {
        let error = html(text, markdown, mentions).err().unwrap();
        assert_eq!(error.code, ErrorCode::BadRequest, "{error:?}");
        error.message
    }

    #[test]
    fn plain_text_is_each_line_a_paragraph_and_its_marks_stay_text() {
        let text = html("**hi** <b>\nsecond", false, &[]).unwrap();
        assert_eq!(text.html(), "<p>**hi** &lt;b&gt;</p><p>second</p>");
        assert!(text.mentioned().is_empty());
    }

    #[test]
    fn markdown_makes_the_marks_and_blocks_the_format_bar_makes() {
        let source = "# Title\n#### Deep\n\n**bold** *italic* ~~gone~~ `code` [doc](https://example.invalid/doc)\n\
                      line two\n\n- one\n  - inner\n- two\n\n1. first\n2. second\n\n> quoted\n> more\n\n\
                      ```rust\nfn main() {}\n```\n\n---\n\n<b>raw</b>\n\n![](https://example.invalid/p.png)";
        let text = html(source, true, &[]).unwrap();
        assert_eq!(
            text.html(),
            "<h1>Title</h1><h3>Deep</h3><p><strong>bold</strong> <i>italic</i> <s>gone</s> <code>code</code> <a href=\"https://example.invalid/doc\" rel=\"noreferrer noopener\" title=\"https://example.invalid/doc\" target=\"_blank\">doc</a><br>line two</p>\
             <ul><li>one<ul><li>inner</li></ul></li><li>two</li></ul><ol><li>first</li><li>second</li></ol>\
             <blockquote><p>quoted<br>more</p></blockquote><pre class=\"language-plaintext\"><code>fn&nbsp;main()&nbsp;{}</code></pre>\
             <hr><p>&lt;b&gt;raw&lt;/b&gt;</p><p><a href=\"https://example.invalid/p.png\" rel=\"noreferrer noopener\" title=\"https://example.invalid/p.png\" target=\"_blank\">https://example.invalid/p.png</a></p>"
        );
    }

    #[test]
    fn a_loose_list_item_keeps_its_paragraphs_as_lines() {
        let text = html("- one\n\n  more\n- two", true, &[]).unwrap();
        assert_eq!(text.html(), "<ul><li>one<br>more</li><li>two</li></ul>");
    }

    #[test]
    fn each_tag_of_a_member_or_everyone_is_a_mention_outside_code_and_links() {
        let text = html(
            "@Bea Lab, see `@Bea Lab` and [@Bea Lab](https://example.invalid) @Bea Labs @All",
            true,
            &[mention(BEA, None), mention("everyone", Some("All"))],
        )
        .unwrap();
        let link = "<a href=\"https://example.invalid\" rel=\"noreferrer noopener\" title=\"https://example.invalid/\" target=\"_blank\">";
        assert_eq!(
            text.html(),
            format!(
                "<p>{MENTION_0_BEA_LAB}, see <code>@Bea Lab</code> and {link}@Bea Lab</a> @Bea Labs {MENTION_1_ALL}</p>"
            )
        );
        let mentioned: Vec<&str> = text.mentioned().values().map(Mri::as_str).collect();
        assert_eq!(mentioned, [BEA, GROUP]);
    }

    #[test]
    fn a_longer_name_is_placed_before_a_shorter_one_it_starts_with() {
        let text = html(
            "@Bea and @Bea Lab",
            false,
            &[mention(NAMELESS, Some("Bea")), mention(BEA, None)],
        )
        .unwrap();
        assert_eq!(text.html(), format!("<p>{MENTION_0_BEA} and {MENTION_1_BEA_LAB}</p>"));
    }

    #[test]
    fn a_mention_the_box_does_not_offer_or_the_text_does_not_hold_is_refused() {
        assert!(refused("@X", false, &[mention(OUTSIDER, Some("X"))]).contains("isn't someone to mention here"));
        assert!(refused("@Me", false, &[mention(ME, Some("Me"))]).contains("isn't someone to mention here"));
        assert!(refused("hi", false, &[mention(BEA, None)]).contains("holds no @Bea Lab"));
        assert!(refused("`@Bea Lab`", true, &[mention(BEA, None)]).contains("holds no @Bea Lab"));
        let one_to_one = text_of(
            &Roster,
            "19:a_b@unq.gbl.spaces",
            "@Everyone",
            false,
            &[mention("everyone", None)],
        );
        assert!(one_to_one.err().unwrap().message.contains("only a group chat"));
    }

    #[test]
    fn a_mention_with_an_empty_name_is_refused() {
        assert!(refused("ping @ now", false, &[mention(BEA, Some(""))]).contains("empty name"));
        assert!(refused("ping @  now", false, &[mention(BEA, Some(" "))]).contains("empty name"));
    }

    #[test]
    fn a_member_with_no_name_is_offered_by_mri() {
        let text = html(&format!("@{NAMELESS}"), false, &[mention(NAMELESS, None)]).unwrap();
        let mentioned: Vec<&str> = text.mentioned().values().map(Mri::as_str).collect();
        assert_eq!(mentioned, [NAMELESS]);
    }

    #[test]
    fn a_failed_person_read_is_the_engine_error() {
        let error = text_of(&Roster, UNREAD_GROUP, "@Bea Lab", false, &[mention(BEA, None)])
            .err()
            .unwrap();
        assert_eq!(error.code, engine_error(&EngineError::Stopped).code, "{error:?}");
    }

    #[test]
    fn a_mention_in_a_stopped_engine_is_the_engine_error() {
        let error = text_of(
            &teams_ui::StoppedCore::new(ME),
            GROUP,
            "@Bea Lab",
            false,
            &[mention(BEA, None)],
        )
        .err()
        .unwrap();
        assert_eq!(error.code, engine_error(&EngineError::Stopped).code, "{error:?}");
    }

    #[test]
    fn an_email_autolink_is_a_mailto_link() {
        let text = html("mail <me@example.invalid>", true, &[]).unwrap();
        assert_eq!(
            text.html(),
            "<p>mail <a href=\"mailto:me@example.invalid\" rel=\"noreferrer noopener\" title=\"mailto:me@example.invalid\" target=\"_blank\">me@example.invalid</a></p>"
        );
    }

    #[test]
    fn an_image_in_a_link_keeps_the_link_for_its_text_and_after_it() {
        let link = "<a href=\"https://example.invalid/run\" rel=\"noreferrer noopener\" title=\"https://example.invalid/run\" target=\"_blank\">";
        let badge = html(
            "[![build](https://example.invalid/b.svg)](https://example.invalid/run)",
            true,
            &[],
        )
        .unwrap();
        assert_eq!(badge.html(), format!("<p>{link}build</a></p>"));
        let after = html(
            "[![x](https://example.invalid/i.png) docs](https://example.invalid/run)",
            true,
            &[],
        )
        .unwrap();
        assert_eq!(after.html(), format!("<p>{link}x docs</a></p>"));
    }

    #[test]
    fn an_image_in_the_text_of_an_image_ends_with_its_links() {
        let link = "<a href=\"https://example.invalid/u1\" rel=\"noreferrer noopener\" title=\"https://example.invalid/u1\" target=\"_blank\">";
        let text = html(
            "![a ![b](https://example.invalid/u2)](https://example.invalid/u1) @Bea Lab\n\nnext",
            true,
            &[mention(BEA, None)],
        )
        .unwrap();
        assert_eq!(
            text.html(),
            format!("<p>{link}a b</a> {MENTION_0_BEA_LAB}</p><p>next</p>")
        );
        let only_nested = html(
            "![![b](https://example.invalid/u2)](https://example.invalid/u1)",
            true,
            &[],
        )
        .unwrap();
        assert_eq!(only_nested.html(), format!("<p>{link}b</a></p>"));
    }

    #[test]
    fn a_link_in_the_text_of_an_image_gives_back_the_image_link() {
        let outer = "<a href=\"https://example.invalid/u1\" rel=\"noreferrer noopener\" title=\"https://example.invalid/u1\" target=\"_blank\">";
        let inner = "<a href=\"https://example.invalid/u3\" rel=\"noreferrer noopener\" title=\"https://example.invalid/u3\" target=\"_blank\">";
        let text = html(
            "![a [b](https://example.invalid/u3) c @Bea Lab](https://example.invalid/u1)",
            true,
            &[],
        )
        .unwrap();
        assert_eq!(
            text.html(),
            format!("<p>{outer}a </a>{inner}b</a>{outer} c @Bea Lab</a></p>")
        );
    }

    #[test]
    fn an_empty_text_or_a_link_teams_does_not_take_is_refused() {
        assert!(refused(" \n ", true, &[]).contains("empty"));
        assert!(refused("[x](javascript:alert(1))", true, &[]).contains("Teams doesn't take that text"));
    }

    #[test]
    fn a_heading_is_level_three_at_most() {
        assert_eq!(heading(HeadingLevel::H1), 1);
        assert_eq!(heading(HeadingLevel::H2), 2);
        assert_eq!(heading(HeadingLevel::H6), TOP_HEADING);
    }
}
