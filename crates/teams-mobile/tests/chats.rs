//! The chat list and the chat view of the facade, end to end against an in-process own server: the rows of the list
//! (names, faces, previews, unread), a chat's messages with their rich text, older history, a picture through the
//! engine's download path, the read receipt that clears the unread count, a new message and typing that come live.
//! The peer is an engine of `teams-core` on the same server, as another user's client. Made-up users only; nothing
//! leaves loopback.

#[expect(dead_code, reason = "this binary does not ask for a setup code")]
mod support;

#[expect(dead_code, reason = "this binary reads no engine requests of the peer")]
#[path = "support/peer.rs"]
mod peer;

use std::time::{Duration, Instant};

use peer::{PNG, Peer};
use support::own_server::{self, OwnServer, PASSWORD};
use support::{TestResult, block_on, config, within, xor_platform};
use teams_mobile::{
    AccountSession, Block, Change, ChatItem, ChatKind, ChatList, ChatPage, ChatRow, ChatView, ClockRecord,
    FirstRunChoices, Mark, MessageRow, Mobile, Older, OwnServerForm, OwnSignInEnd, Presence,
};
use teams_proto::chat::{List, Marks, Node, Quote};

const ONE: &str = "one@example.test";
const CLEO: &str = "cleo@example.test";
const PEER: &str = "peer@example.test";
const DEE: &str = "dee@example.test";
const WAIT: Duration = Duration::from_secs(60);

fn clock() -> ClockRecord {
    ClockRecord {
        now_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX)),
        zone: "UTC".to_owned(),
        utc_offset_minutes: 0,
        twelve_hour: false,
    }
}

/// The world of a test: a server with the account's user, Cleo and the peer; the account signed in on a facade with
/// read receipts on; its running session; the peer's client.
struct World {
    _dir: tempfile::TempDir,
    server: OwnServer,
    mobile: std::sync::Arc<Mobile>,
    session: std::sync::Arc<AccountSession>,
    peer: Peer,
    one: String,
    cleo: String,
}

fn world(receipts: bool) -> TestResult<World> {
    let server = OwnServer::start()?;
    server.add_admin()?;
    let one = server.add_user(ONE, "One Example")?;
    let cleo = server.add_user(CLEO, "Cleo Sea")?;
    server.add_user(PEER, "Peer Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    block_on(mobile.confirm_first_run(FirstRunChoices {
        send_typing: true,
        send_read_receipts: receipts,
        send_presence: true,
    }))?;
    let form = OwnServerForm {
        address: server.origin.clone(),
        ca_file: server.ca_file.display().to_string(),
    };
    let account = match block_on(mobile.own_sign_in(None, form, ONE.to_owned(), PASSWORD.to_owned()))? {
        OwnSignInEnd::Signed { account } => account,
        other => return Err(format!("not signed in: {other:?}").into()),
    };
    let session = block_on(mobile.account(account.id))?;
    let peer = Peer::start(&server, PEER, "Peer Example")?;
    Ok(World {
        _dir: dir,
        server,
        mobile,
        session,
        peer,
        one,
        cleo,
    })
}

/// Pulls changes until `wanted` takes one.
fn pull_until(session: &AccountSession, wanted: impl Fn(&Change) -> bool) -> TestResult {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if within(session.next_events(64))??.iter().any(&wanted) {
            return Ok(());
        }
    }
    Err("the change did not come".into())
}

/// Asks for the list until `wanted` holds of it.
fn list_until(session: &AccountSession, wanted: impl Fn(&ChatList) -> bool) -> TestResult<ChatList> {
    let deadline = Instant::now() + WAIT;
    loop {
        let list = within(session.chats(clock()))??;
        if wanted(&list) {
            return Ok(list);
        }
        if Instant::now() > deadline {
            return Err(format!("the list did not come: {list:?}").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Asks for the page until `wanted` holds of it.
fn page_until(view: &ChatView, wanted: impl Fn(&ChatPage) -> bool) -> TestResult<ChatPage> {
    let deadline = Instant::now() + WAIT;
    loop {
        let page = within(view.page(clock()))??;
        if wanted(&page) {
            return Ok(page);
        }
        if Instant::now() > deadline {
            return Err(format!("the page did not come: {page:?}").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn row<'a>(list: &'a ChatList, id: &str) -> Option<&'a ChatRow> {
    list.favorites.iter().chain(&list.chats).find(|row| row.id == id)
}

fn messages(page: &ChatPage) -> Vec<&MessageRow> {
    page.items
        .iter()
        .filter_map(|item| match item {
            ChatItem::Message { message } => Some(message),
            _ => None,
        })
        .collect()
}

fn text_of(message: &MessageRow) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { spans, .. } => Some(spans.iter().map(|span| span.text.as_str()).collect::<String>()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn text(text: &str) -> Node {
    Node::Text {
        text: text.to_owned(),
        marks: Marks::NONE,
    }
}

#[test]
fn a_chat_lists_with_its_name_face_preview_and_unread_then_opens_and_reads() -> TestResult {
    let world = world(true)?;
    let chat = world.peer.chat_with(&world.one)?;
    world.peer.send(&chat, "First made-up message")?;
    world.peer.send(&chat, "Second made-up message")?;
    listed_unread(&world, &chat)?;
    let view = opened(&world, &chat)?;
    read_clears_unread(&world, &view, &chat)?;
    comes_live(&world, &view, &chat)
}

/// The chat's row: its name, face, partner, time and unread count.
fn listed_unread(world: &World, chat: &str) -> TestResult {
    let list = list_until(&world.session, |list| {
        row(list, chat).is_some_and(|row| row.preview == "Second made-up message" && row.unread > 0)
    })?;
    let shown = row(&list, chat).ok_or("the chat's row")?;
    assert_eq!(shown.name, "Peer Example");
    assert_eq!(shown.kind, ChatKind::OneToOne);
    assert_eq!(shown.faces.len(), 1);
    assert_eq!(shown.faces[0].initials, "PE");
    assert!(shown.partner.as_deref().is_some_and(|mri| mri.starts_with("8:orgid:")));
    assert!(!shown.time.is_empty());
    assert_eq!(list.unread_chats, 1);
    assert!(list.favorites.is_empty());
    Ok(())
}

/// The chat opened: its header and its two messages under one header.
fn opened(world: &World, chat: &str) -> TestResult<std::sync::Arc<ChatView>> {
    let view = world.session.open_chat(chat.to_owned());
    assert_eq!(view.id(), chat);
    within(view.sync())??;
    let page = page_until(&view, |page| messages(page).len() >= 2)?;
    assert_eq!(page.header.name, "Peer Example");
    assert_eq!(page.header.kind, ChatKind::OneToOne);
    assert!(page.header.partner.is_some());
    assert!(matches!(page.items.first(), Some(ChatItem::Day { label }) if label == "Today"));
    let shown = messages(&page);
    assert_eq!(text_of(shown[shown.len() - 2]), "First made-up message");
    assert_eq!(text_of(shown[shown.len() - 1]), "Second made-up message");
    // one sender within minutes: one header
    assert!(shown[shown.len() - 2].header && !shown[shown.len() - 1].header);
    assert_eq!(shown[0].sender, "Peer Example");
    assert!(!shown[0].own && !shown[0].edited);
    assert_eq!(page.newest.as_deref(), Some(shown[shown.len() - 1].id.as_str()));
    Ok(view)
}

/// The read receipt moves the horizon, also when the app stops waiting for it (it leaves the chat): the row is read,
/// and a second read has nothing to do. The engine takes a write at the first poll, so this does not show the spawn
/// of `ChatView::read`.
fn read_clears_unread(world: &World, view: &ChatView, chat: &str) -> TestResult {
    // polled once, then dropped
    let left = futures_util::FutureExt::now_or_never(view.read());
    assert!(left.is_none(), "the read was left before its write ended");
    assert!(!within(view.read())??);
    let list = list_until(&world.session, |list| {
        row(list, chat).is_some_and(|row| row.unread == 0)
    })?;
    assert_eq!(list.unread_chats, 0);
    Ok(())
}

/// A new message comes live: in the list and in the open chat, after the "New messages" divider of a new view.
fn comes_live(world: &World, view: &ChatView, chat: &str) -> TestResult {
    world.peer.send(chat, "A live made-up message")?;
    pull_until(
        &world.session,
        |change| matches!(change, Change::Messages { conversation } if *conversation == chat),
    )?;
    let list = list_until(&world.session, |list| {
        row(list, chat).is_some_and(|row| row.preview == "A live made-up message")
    })?;
    assert_eq!(row(&list, chat).map(|row| row.unread), Some(1));
    let page = page_until(view, |page| {
        messages(page)
            .last()
            .is_some_and(|last| text_of(last) == "A live made-up message")
    })?;
    assert!(
        !page
            .items
            .iter()
            .any(|item| matches!(item, ChatItem::NewMessages { .. }))
    );
    let again = world.session.open_chat(chat.to_owned());
    let page = page_until(&again, |page| messages(page).len() >= 3)?;
    let divider = page
        .items
        .iter()
        .position(|item| matches!(item, ChatItem::NewMessages { label } if label == "New messages"))
        .ok_or("the divider")?;
    assert!(matches!(&page.items[divider + 1], ChatItem::Message { message } if message.header));
    Ok(())
}

#[test]
fn without_read_receipts_the_chat_stays_unread() -> TestResult {
    let world = world(false)?;
    let chat = world.peer.chat_with(&world.one)?;
    world.peer.send(&chat, "Made-up and unread")?;
    list_until(&world.session, |list| {
        row(list, &chat).is_some_and(|row| row.unread == 1)
    })?;
    let view = world.session.open_chat(chat);
    page_until(&view, |page| !messages(page).is_empty())?;
    assert!(!within(view.read())??);
    drop(world.mobile);
    Ok(())
}

#[test]
fn rich_text_reads_into_blocks_and_a_picture_comes_through_the_engine() -> TestResult {
    let world = world(true)?;
    let chat = world.peer.chat_with(&world.one)?;
    world.peer.send_rich(
        &chat,
        vec![
            Node::Paragraph(vec![
                Node::Text {
                    text: "Bold".to_owned(),
                    marks: Marks::BOLD,
                },
                text(" and "),
                Node::Link {
                    href: "https://example.test/made-up".to_owned(),
                    children: vec![text("a link")],
                },
            ]),
            Node::List(List {
                ordered: true,
                start: 1,
                items: vec![vec![text("one")], vec![text("two")]],
            }),
            Node::Quote(Quote {
                body: vec![Node::Paragraph(vec![text("quoted")])],
                ..Quote::default()
            }),
        ],
    )?;
    world.peer.send_picture(&chat, "A made-up picture:")?;
    let view = world.session.open_chat(chat.clone());
    let page = page_until(&view, |page| messages(page).len() >= 2)?;
    let shown = messages(&page);
    let rich = &shown[shown.len() - 2].blocks;
    let Some(Block::Text { spans, .. }) = rich.first() else {
        return Err(format!("not a line: {rich:?}").into());
    };
    assert_eq!(spans[0].text, "Bold");
    assert_eq!(spans[0].marks, vec![Mark::Bold]);
    assert!(
        spans
            .iter()
            .any(|span| span.link.as_deref() == Some("https://example.test/made-up"))
    );
    let marks: Vec<Option<&str>> = rich
        .iter()
        .filter_map(|block| match block {
            Block::Text { mark, list, .. } if *list > 0 => Some(mark.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(marks, vec![Some("1."), Some("2.")]);
    assert!(rich.iter().any(|block| matches!(block, Block::Text { quote: 1, .. })));

    let picture = &shown[shown.len() - 1].blocks;
    let src = picture
        .iter()
        .find_map(|block| match block {
            Block::Picture { src, width, height, .. } => Some((src.clone(), *width, *height)),
            _ => None,
        })
        .ok_or("the picture block")?;
    assert_eq!((src.1, src.2), peer::PNG_SIZE);
    let bytes = within(world.session.picture(src.0))??.ok_or("the picture")?;
    assert_eq!(bytes.mime, "image/png");
    assert_eq!(bytes.bytes, PNG.to_vec());
    let list = list_until(&world.session, |list| row(list, &chat).is_some())?;
    assert!(row(&list, &chat).is_some_and(|row| row.preview.starts_with("A made-up picture")));
    assert_eq!(
        within(world.session.picture("https://example.test/not-a-picture".to_owned()))??,
        None
    );
    Ok(())
}

#[test]
fn older_history_loads_until_the_chat_s_beginning() -> TestResult {
    let world = world(true)?;
    let chat = world.peer.chat_with(&world.one)?;
    for at in 0..120 {
        world.peer.send(&chat, &format!("Made-up message {at}"))?;
    }
    let view = world.session.open_chat(chat.clone());
    within(view.sync())??;
    let first = page_until(&view, |page| !messages(page).is_empty())?;
    assert!(messages(&first).len() < 120);
    assert!(!first.beginning);
    let deadline = Instant::now() + WAIT;
    loop {
        match within(view.older())?? {
            Older::Beginning => break,
            Older::Loaded | Older::Nothing => {}
        }
        assert!(Instant::now() < deadline, "the beginning came in time");
    }
    assert_eq!(within(view.older())??, Older::Beginning);
    let all = page_until(&view, |page| messages(page).len() == 120)?;
    assert!(all.beginning);
    assert_eq!(
        messages(&all).first().map(|first| text_of(first)).as_deref(),
        Some("Made-up message 0")
    );
    Ok(())
}

#[test]
fn group_chats_take_their_topic_or_their_people_and_typing_names_them() -> TestResult {
    let world = world(true)?;
    let named = world
        .peer
        .group_with(&[&world.one, &world.cleo], Some("Made-up project"))?;
    let unnamed = world.peer.group_with(&[&world.one, &world.cleo], None)?;
    world.peer.send(&named, "In the named group")?;
    world.peer.send(&unnamed, "In the other group")?;
    let list = list_until(&world.session, |list| {
        row(list, &unnamed).is_some_and(|row| !row.name.contains("Unknown")) && row(list, &named).is_some()
    })?;
    let topic = row(&list, &named).ok_or("the named group")?;
    assert_eq!(topic.name, "Made-up project");
    assert_eq!(topic.kind, ChatKind::Group);
    assert_eq!(topic.faces.len(), 2);
    assert_eq!(topic.partner, None);
    assert_eq!(topic.presence, Presence::Unknown);
    assert_eq!(row(&list, &unnamed).map(|row| row.name.as_str()), Some("Cleo and Peer"));
    assert_eq!(list.unread_chats, 2);

    let view = world.session.open_chat(unnamed.clone());
    world.peer.types(&unnamed)?;
    pull_until(
        &world.session,
        |change| matches!(change, Change::Typing { conversation, on: true, .. } if *conversation == unnamed),
    )?;
    let peer = world.peer.mri();
    assert_eq!(
        within(view.typing_line(vec![peer.clone()]))?.as_deref(),
        Some("Peer Example is typing…")
    );
    // the account itself is left out
    let me = format!("8:orgid:{}", world.one);
    assert_eq!(
        within(view.typing_line(vec![me.clone(), peer.clone()]))?.as_deref(),
        Some("Peer Example is typing…")
    );
    assert_eq!(within(view.typing_line(vec![me]))?, None);
    assert_eq!(
        within(view.typing_line(vec![peer, "8:orgid:made-up-unknown".to_owned()]))?.as_deref(),
        Some("Peer Example and Unknown user are typing…")
    );
    assert_eq!(within(view.typing_line(Vec::new()))?, None);
    Ok(())
}

#[test]
fn the_notes_chat_s_header_names_the_account_as_its_row_does() -> TestResult {
    let world = world(true)?;
    let view = world.session.open_chat("48:notes".to_owned());
    let me = format!("8:orgid:{}", world.one);
    let page = page_until(&view, |page| page.header.name != "You")?;
    assert_eq!(page.header.name, "One Example (You)");
    assert_eq!(page.header.kind, ChatKind::Notes);
    assert_eq!(page.header.partner.as_deref(), Some(me.as_str()));
    assert_eq!(page.header.faces.len(), 1);
    assert!(!page.header.faces[0].initials.is_empty());
    assert!(!page.header.muted);
    Ok(())
}

#[test]
fn a_thread_s_event_names_someone_who_never_wrote_in_the_chat() -> TestResult {
    let world = world(true)?;
    let dee = world.server.add_user(DEE, "Dee Example")?;
    let group = world
        .peer
        .group_with(&[&world.one, &world.cleo], Some("Made-up additions"))?;
    world.peer.send(&group, "Before the addition")?;
    world.peer.add_to(&group, &[&dee])?;
    let view = world.session.open_chat(group);
    let added = "Peer Example added Dee Example to the chat.";
    page_until(&view, |page| {
        page.items
            .iter()
            .any(|item| matches!(item, ChatItem::Event { text, .. } if text == added))
    })?;
    Ok(())
}
