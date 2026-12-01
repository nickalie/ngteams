//! A message's rich text made flat (`rich.rs`): every kind of node the sanitized model keeps, made-up content only.

use teams_app::chat_text::{Clock, HourCycle};
use teams_proto::chat::parse_html;

use super::{Block, Cell, Mark, Span, TextSize, blocks};

fn clock() -> Clock {
    Clock::new(1_796_135_400_000, 0, HourCycle::TwentyFour)
}

fn read(html: &str) -> Vec<Block> {
    blocks(&parse_html(html), &clock())
}

fn plain(text: &str) -> Span {
    Span {
        text: text.to_owned(),
        ..Span::default()
    }
}

fn line(spans: Vec<Span>) -> Block {
    Block::Text {
        spans,
        heading: 0,
        indent: 0,
        list: 0,
        mark: None,
        quote: 0,
    }
}

#[test]
fn runs_keep_their_marks_links_mentions_and_styles() {
    let shown = read(
        "<p><b>bold</b> <i>it</i> <u>un</u> <s>st</s> <code>co</code> \
         <a href=\"https://example.test/a\">link</a> \
         <span itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">Sam</span> \
         <span style=\"color:#ff0000; background-color:#00ff00; font-size:x-large\">big</span>\
         <span style=\"font-size:xx-small\">small</span><br>next</p>",
    );
    let [Block::Text { spans, .. }] = shown.as_slice() else {
        panic!("one line: {shown:?}");
    };
    let find = |text: &str| spans.iter().find(|span| span.text == text).unwrap();
    assert_eq!(find("bold").marks, vec![Mark::Bold]);
    assert_eq!(find("it").marks, vec![Mark::Italic]);
    assert_eq!(find("un").marks, vec![Mark::Underline]);
    assert_eq!(find("st").marks, vec![Mark::Strike]);
    assert_eq!(find("co").marks, vec![Mark::Code]);
    assert_eq!(find("link").link.as_deref(), Some("https://example.test/a"));
    assert!(find("Sam").mention);
    let big = find("big");
    assert_eq!(
        (big.color, big.highlight, big.size),
        (Some(0xff_0000), Some(0x00_ff00), TextSize::Large)
    );
    assert_eq!(find("small").size, TextSize::Small);
    assert!(spans.iter().any(|span| span.text.contains('\n')));
}

#[test]
fn blocks_keep_headings_indents_lists_and_their_marks() {
    let shown = read(
        "<h2>Title</h2><p style=\"margin-left:80px\">deep</p>\
         <ul><li>dot</li><li>dot two<ol start=\"3\"><li>three</li></ol></li></ul><p>   </p>",
    );
    assert!(matches!(&shown[0], Block::Text { heading: 2, spans, .. } if spans[0].text == "Title"));
    assert!(matches!(&shown[1], Block::Text { indent: 2, .. }));
    let items: Vec<(u8, Option<&str>)> = shown[2..]
        .iter()
        .map(|block| match block {
            Block::Text { list, mark, .. } => (*list, mark.as_deref()),
            other => panic!("not a line: {other:?}"),
        })
        .collect();
    assert_eq!(items, vec![(1, Some("•")), (1, Some("•")), (2, Some("3."))]);
}

#[test]
fn quotes_carry_their_depth_and_a_reply_s_header() {
    let shown = read(
        "<blockquote itemtype=\"http://schema.skype.com/Reply\" itemid=\"1\">\
         <strong itemprop=\"mri\" itemid=\"8:orgid:made-up\">Sam Example</strong>\
         <span itemprop=\"time\" itemid=\"1796135400000\"></span>\
         <p itemprop=\"preview\">earlier</p></blockquote><p>answer</p>",
    );
    assert_eq!(
        shown[0],
        Block::QuoteHeader {
            name: Some("Sam Example".to_owned()),
            time: Some("12/1/2026 14:30".to_owned()),
            forwarded: false,
            quote: 1,
        }
    );
    assert!(matches!(&shown[1], Block::Text { quote: 1, .. }));
    assert_eq!(shown[2], line(vec![plain("answer")]));
    let plain_quote = read("<blockquote><p>said</p></blockquote>");
    assert!(matches!(plain_quote.as_slice(), [Block::Text { quote: 1, .. }]));
    let forward =
        read("<blockquote itemtype=\"http://schema.skype.com/Forward\" itemid=\"1\"><p>passed on</p></blockquote>");
    assert!(matches!(&forward[0], Block::QuoteHeader { forwarded: true, .. }));
}

#[test]
fn pictures_code_and_rules_are_blocks_of_their_own() {
    let shown = read(
        "<p>see <img src=\"https://example.test/ams/v1/objects/0-weu-d1-made/views/imgo\" \
         itemtype=\"http://schema.skype.com/AMSImage\" width=\"96\" height=\"64\" alt=\"image\"> after \
         <img src=\"https://example.test/e.png\" itemtype=\"http://schema.skype.com/Emoji\" alt=\"🙂\"></p>\
         <pre class=\"language-rust\">let a = 1;\nlet b = 2;</pre><hr>",
    );
    assert_eq!(shown[0], line(vec![plain("see")]));
    assert!(matches!(&shown[1], Block::Picture { width: 96, height: 64, alt: Some(alt), .. } if alt == "image"));
    assert!(
        matches!(&shown[2], Block::Text { spans, .. } if spans[0].text.contains("after") && spans[0].text.contains('🙂'))
    );
    assert_eq!(
        shown[3],
        Block::Code {
            text: "let a = 1;\nlet b = 2;".to_owned(),
            quote: 0
        }
    );
    assert_eq!(shown[4], Block::Rule { quote: 0 });
}

#[test]
fn a_table_s_cells_are_lines_of_spans() {
    let shown = read(
        "<table><tr><th>Head <img src=\"https://example.test/p.png\" alt=\"pic\"></th>\
         <td><p>one</p><ul><li>two</li></ul><br>three</td>\
         <td><a href=\"https://example.test/x\">ln</a><span style=\"color:#000001\">c</span><code>k</code>\
         <blockquote>q</blockquote><hr><pre>pre</pre>\
         <span itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">M</span><h3>h</h3>\
         <img src=\"https://example.test/s.gif\" itemtype=\"http://schema.skype.com/Sticker\" alt=\"wave\">\
         <table><tr><td>in</td></tr></table></td></tr></table>",
    );
    let Block::Table { rows, quote: 0 } = &shown[0] else {
        panic!("a table: {shown:?}");
    };
    let text = |cell: &Cell| cell.spans.iter().map(|span| span.text.as_str()).collect::<String>();
    assert!(rows[0][0].header);
    assert!(text(&rows[0][0]).contains("pic"));
    assert!(text(&rows[0][1]).contains("one") && text(&rows[0][1]).contains("two"));
    let rich = text(&rows[0][2]);
    for part in ["ln", "c", "k", "q", "pre", "M", "h", "wave", "in"] {
        assert!(rich.contains(part), "{part} in {rich}");
    }
    assert!(rows[0][2].spans.iter().any(|span| span.mention));
    assert!(rows[0][2].spans.iter().any(|span| span.link.is_some()));
}

#[test]
fn a_sticker_is_a_picture_and_an_image_without_size_has_none() {
    let shown =
        read("<p><img src=\"https://example.test/s.gif\" itemtype=\"http://schema.skype.com/Sticker\" alt=\" \"></p>");
    assert!(matches!(
        &shown[0],
        Block::Picture {
            width: 0,
            height: 0,
            alt: None,
            ..
        }
    ));
    assert!(read("").is_empty());
}
