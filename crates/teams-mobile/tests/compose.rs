//! What an open chat and New message write, end to end against an in-process own server: a message with marks, a
//! link and a mention, a reply, an edit, a delete, a reaction set and taken back, the mention picker, typing, a post
//! that waits while the server is down, and a new chat with its first message. Each write must reach the peer, an
//! engine of `teams-core` on the same server, as another user's client. Made-up users only; nothing leaves loopback.

#[expect(dead_code, reason = "this binary does not ask for a setup code")]
mod support;

#[expect(dead_code, reason = "this binary sends no picture")]
#[path = "support/peer.rs"]
mod peer;

use std::sync::Arc;
use std::time::{Duration, Instant};

use peer::Peer;
use support::own_server::{self, OwnServer, PASSWORD};
use support::{TestResult, block_on, config, within, xor_platform};
use teams_mobile::{
    AccountSession, Again, ChatItem, ChatPage, ChatView, ClockRecord, Draft, FirstRunChoices, LinkRange, Mark,
    MarkRange, MentionRange, MentionTarget, MessageRow, Mobile, MobileError, OwnServerForm, OwnSignInEnd,
};
use teams_store::Message;

const ONE: &str = "one@example.test";
const CLEO: &str = "cleo@example.test";
const PEER: &str = "peer@example.test";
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

struct World {
    _dir: tempfile::TempDir,
    server: Option<OwnServer>,
    _mobile: Arc<Mobile>,
    session: Arc<AccountSession>,
    peer: Peer,
    one: String,
    cleo: String,
}

fn world(typing: bool) -> TestResult<World> {
    let server = OwnServer::start()?;
    server.add_admin()?;
    let one = server.add_user(ONE, "One Example")?;
    let cleo = server.add_user(CLEO, "Cleo Sea")?;
    server.add_user(PEER, "Peer Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    block_on(mobile.confirm_first_run(FirstRunChoices {
        send_typing: typing,
        send_read_receipts: false,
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
        server: Some(server),
        _mobile: mobile,
        session,
        peer,
        one,
        cleo,
    })
}

fn draft(text: &str) -> Draft {
    Draft {
        text: text.to_owned(),
        ..Draft::default()
    }
}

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
            teams_mobile::Block::Text { spans, .. } => {
                Some(spans.iter().map(|span| span.text.as_str()).collect::<String>())
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The message of the peer's store in `chat` that `wanted` takes, once the peer synced it.
fn peer_sees(peer: &Peer, chat: &str, wanted: impl Fn(&Message) -> bool) -> TestResult<Message> {
    let deadline = Instant::now() + WAIT;
    loop {
        let _ = block_on(peer.requests().sync_conversation(chat.to_owned()));
        let page = block_on(peer.requests().messages(chat.to_owned(), None, 50))?;
        if let Some(found) = page.messages.into_iter().find(|message| wanted(message)) {
            return Ok(found);
        }
        if Instant::now() > deadline {
            return Err("the peer did not see the write".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The 1:1 chat of the peer and the account, with one message of the peer, open on the account's side.
fn chat_open(world: &World) -> TestResult<(String, Arc<ChatView>, String)> {
    let chat = world.peer.chat_with(&world.one)?;
    let hello = world.peer.send(&chat, "Hello from the peer")?;
    let view = world.session.open_chat(chat.clone());
    within(view.sync())??;
    page_until(&view, |page| messages(page).iter().any(|message| message.id == hello))?;
    Ok((chat, view, hello))
}

#[test]
fn a_message_a_reply_an_edit_a_delete_and_a_reaction_reach_the_peer() -> TestResult {
    let world = world(true)?;
    let (chat, view, hello) = chat_open(&world)?;
    let page = within(view.page(clock()))??;
    let theirs = messages(&page)
        .into_iter()
        .find(|message| message.id == hello)
        .ok_or("hello")?;
    assert!(theirs.actions.reply && theirs.actions.react && !theirs.actions.edit && !theirs.actions.delete);

    sends_marks_links_and_a_mention(&world, &view, &chat)?;
    receipt_goes_for_the_peer_s_message(&view, &hello)?;
    let own = replies(&world, &view, &chat, &hello)?;
    edits(&world, &view, &chat, &own)?;
    reacts(&world, &view, &chat, &hello)?;
    deletes(&world, &view, &chat, &own)?;
    assert!(within(view.typing())?);
    // once per throttle
    assert!(!within(view.typing())?);
    assert_eq!(within(view.quick_reactions())?.len(), 6);
    assert!(within(view.resend(i64::MAX))?.is_err());
    Ok(())
}

/// The account's own message is the newest, but the receipt key stays on the peer's message below it.
fn receipt_goes_for_the_peer_s_message(view: &ChatView, hello: &str) -> TestResult {
    let page = page_until(view, |page| {
        messages(page).last().is_some_and(|last| last.own && !last.pending)
    })?;
    let newest = messages(&page).last().map(|last| last.id.clone());
    assert_eq!(page.newest, newest);
    assert_ne!(page.newest.as_deref(), Some(hello));
    assert_eq!(page.newest_readable.as_deref(), Some(hello));
    Ok(())
}

fn sends_marks_links_and_a_mention(world: &World, view: &ChatView, chat: &str) -> TestResult {
    let peer_mri = world.peer.mri();
    let text = "Hi Peer Example, the bold plan";
    let sent = Draft {
        text: text.to_owned(),
        marks: vec![MarkRange {
            start: 21,
            end: 25,
            mark: Mark::Bold,
        }],
        mentions: vec![MentionRange {
            start: 3,
            end: 15,
            mri: peer_mri.clone(),
            kind: MentionTarget::Person,
        }],
        links: vec![LinkRange {
            start: 26,
            end: 30,
            href: "https://example.test/plan".to_owned(),
        }],
        kinds: Vec::new(),
    };
    within(view.send(sent, None))??;
    let arrived = peer_sees(&world.peer, chat, |message| message.content.contains("bold</strong>"))?;
    assert!(
        arrived.content.contains("https://example.test/plan"),
        "{}",
        arrived.content
    );
    assert!(
        arrived
            .properties
            .as_deref()
            .is_some_and(|properties| properties.contains(&peer_mri))
    );
    let page = page_until(view, |page| {
        messages(page)
            .iter()
            .any(|message| message.own && !message.pending && text_of(message) == text)
    })?;
    assert!(!messages(&page).iter().any(|message| message.pending));
    let empty = within(view.send(draft("  \n "), None))?;
    assert!(matches!(empty, Err(MobileError::Refused { .. })), "{empty:?}");
    let bad = Draft {
        links: vec![LinkRange {
            start: 0,
            end: 1,
            href: "javascript:void(0)".to_owned(),
        }],
        ..draft("x")
    };
    assert!(matches!(
        within(view.send(bad, None))?,
        Err(MobileError::Refused { .. })
    ));
    Ok(())
}

/// A reply quotes the peer's message; the id of the account's reply.
fn replies(world: &World, view: &ChatView, chat: &str, hello: &str) -> TestResult<String> {
    let replying = within(view.replying(hello.to_owned()))??;
    assert_eq!(replying.sender, "Peer Example");
    assert_eq!(replying.preview, "Hello from the peer");
    within(view.send(draft("A made-up reply"), Some(hello.to_owned())))??;
    let arrived = peer_sees(&world.peer, chat, |message| message.content.contains("A made-up reply"))?;
    assert!(
        arrived.content.contains("schema.skype.com/Reply"),
        "{}",
        arrived.content
    );
    assert!(arrived.content.contains(hello), "{}", arrived.content);
    assert!(matches!(
        within(view.replying("0".to_owned()))?,
        Err(MobileError::NotFound)
    ));
    Ok(arrived.id)
}

fn edits(world: &World, view: &ChatView, chat: &str, own: &str) -> TestResult {
    let page = page_until(view, |page| messages(page).iter().any(|message| message.id == own))?;
    let row = messages(&page)
        .into_iter()
        .find(|message| message.id == own)
        .ok_or("own")?;
    assert!(row.actions.edit && row.actions.delete && row.own);
    let loaded = within(view.edit_draft(own.to_owned()))??.ok_or("the draft")?;
    assert_eq!(loaded.text, "A made-up reply");
    within(view.edit(own.to_owned(), draft("An edited made-up reply")))??;
    let arrived = peer_sees(&world.peer, chat, |message| {
        message.id == own && message.content.contains("An edited made-up reply")
    })?;
    assert!(arrived.edit_time.is_some());
    // the edit keeps the quote of the reply
    assert!(
        arrived.content.contains("schema.skype.com/Reply"),
        "{}",
        arrived.content
    );
    page_until(view, |page| {
        messages(page).iter().any(|message| message.id == own && message.edited)
    })?;
    Ok(())
}

fn reacts(world: &World, view: &ChatView, chat: &str, hello: &str) -> TestResult {
    let one = format!("8:orgid:{}", world.one);
    within(view.react(hello.to_owned(), "like".to_owned()))??;
    let set = |on: bool| -> TestResult {
        let deadline = Instant::now() + WAIT;
        loop {
            let _ = block_on(world.peer.requests().sync_conversation(chat.to_owned()));
            let reactions = block_on(world.peer.requests().reactions(chat.to_owned(), hello.to_owned()))?;
            if reactions
                .iter()
                .any(|reaction| reaction.key == "like" && reaction.user == one)
                == on
            {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!("the reaction is not {on}").into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    set(true)?;
    // the reaction went out on its first attempt, so the chat was read again before `react` returned
    let page = within(view.page(clock()))??;
    let chip = messages(&page)
        .into_iter()
        .find(|message| message.id == hello)
        .and_then(|message| message.reactions.first().cloned())
        .ok_or("the chip")?;
    assert_eq!((chip.count, chip.glyph.as_str(), chip.mine), (1, "\u{1f44d}", true));
    within(view.react(hello.to_owned(), "like".to_owned()))??;
    set(false)
}

fn deletes(world: &World, view: &ChatView, chat: &str, own: &str) -> TestResult {
    within(view.delete(own.to_owned()))??;
    peer_sees(&world.peer, chat, |message| {
        message.id == own && message.delete_time.is_some()
    })?;
    let page = page_until(view, |page| {
        messages(page)
            .iter()
            .any(|message| message.id == own && text_of(message) == "This message was deleted")
    })?;
    let row = messages(&page)
        .into_iter()
        .find(|message| message.id == own)
        .ok_or("own")?;
    assert_eq!(row.actions, teams_mobile::MessageActions::default());
    Ok(())
}

#[test]
fn the_mention_picker_offers_the_members_and_everyone_in_a_group() -> TestResult {
    let world = world(false)?;
    let group = world
        .peer
        .group_with(&[world.one.as_str(), world.cleo.as_str()], Some("Made-up group"))?;
    world.peer.send(&group, "Hello group")?;
    let view = world.session.open_chat(group.clone());
    within(view.sync())??;
    page_until(&view, |page| !messages(page).is_empty())?;
    let names = |query: &str| -> TestResult<Vec<String>> {
        Ok(within(view.mention_candidates(query.to_owned()))??
            .into_iter()
            .map(|candidate| candidate.name)
            .collect())
    };
    let all = names("")?;
    assert!(
        all.contains(&"Peer Example".to_owned()) && all.contains(&"Cleo Sea".to_owned()),
        "{all:?}"
    );
    assert_eq!(all.last().map(String::as_str), Some("Everyone"));
    assert!(!all.contains(&"One Example".to_owned()));
    assert_eq!(names("CLE")?, ["Cleo Sea"]);
    assert_eq!(names("every")?, ["Everyone"]);
    let everyone = Draft {
        mentions: vec![MentionRange {
            start: 0,
            end: 8,
            mri: group.clone(),
            kind: MentionTarget::Everyone,
        }],
        ..draft("Everyone look")
    };
    within(view.send(everyone, None))??;
    let arrived = peer_sees(&world.peer, &group, |message| message.content.contains("look"))?;
    assert!(
        arrived
            .properties
            .as_deref()
            .is_some_and(|properties| properties.contains("everyone"))
    );
    // typing is off in this world
    assert!(!within(view.typing())?);
    Ok(())
}

#[test]
fn a_new_chat_starts_with_its_first_message_and_a_known_chat_takes_it() -> TestResult {
    let world = world(false)?;
    let cleo = format!("8:orgid:{}", world.cleo);
    let peer = world.peer.mri();
    let found = within(world.session.find_people("Cleo".to_owned(), clock()))??;
    assert!(
        found
            .iter()
            .any(|person| person.mri == cleo && person.name == "Cleo Sea"),
        "{found:?}"
    );
    assert!(within(world.session.chat_with(vec![cleo.clone()], None, clock()))??.is_none());
    let refused = within(
        world
            .session
            .start_chat(vec![cleo.clone()], Some("Named".to_owned()), draft("x"), clock()),
    )?;
    assert!(matches!(refused, Err(MobileError::Refused { .. })), "{refused:?}");
    let nobody = within(world.session.start_chat(Vec::new(), None, draft("x"), clock()))?;
    assert!(matches!(nobody, Err(MobileError::Refused { .. })));
    let blank = within(world.session.start_chat(vec![cleo.clone()], None, draft(" "), clock()))?;
    assert!(matches!(blank, Err(MobileError::Refused { .. })));

    let chat = within(
        world
            .session
            .start_chat(vec![cleo.clone()], None, draft("Hello Cleo"), clock()),
    )??;
    let view = world.session.open_chat(chat.clone());
    page_until(&view, |page| {
        messages(page).iter().any(|message| text_of(message) == "Hello Cleo")
    })?;
    let group = within(world.session.start_chat(
        vec![cleo.clone(), peer.clone()],
        Some("Made-up plans".to_owned()),
        draft("Hello both"),
        clock(),
    ))??;
    peer_sees(&world.peer, &group, |message| message.content.contains("Hello both"))?;

    // the 1:1 chat with Cleo now shows in the list: a second message goes there
    let deadline = Instant::now() + WAIT;
    while within(world.session.chat_with(vec![cleo.clone()], None, clock()))??.as_deref() != Some(chat.as_str()) {
        if Instant::now() > deadline {
            return Err("the 1:1 chat did not list".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let again = within(
        world
            .session
            .start_chat(vec![cleo.clone()], None, draft("Again"), clock()),
    )??;
    assert_eq!(again, chat);
    let partners = within(world.session.find_people(String::new(), clock()))??;
    assert!(partners.iter().any(|person| person.mri == cleo), "{partners:?}");
    assert!(within(world.session.chat_with(Vec::new(), None, clock()))??.is_none());
    Ok(())
}

#[test]
fn a_post_waits_while_the_server_is_down_and_offers_nothing_to_send_again_yet() -> TestResult {
    let mut world = world(false)?;
    let (_, view, _) = chat_open(&world)?;
    drop(world.server.take());
    within(view.send(draft("Sent while the server is down"), None))??;
    let page = page_until(&view, |page| messages(page).iter().any(|message| message.pending))?;
    let pending = messages(&page)
        .into_iter()
        .find(|message| message.pending)
        .ok_or("pending")?;
    assert_eq!(text_of(pending), "Sent while the server is down");
    let note = pending.note.clone().ok_or("the note")?;
    assert!(!note.problem && note.again == Again::No, "{note:?}");
    assert_eq!(page.newest.as_deref(), Some(pending.id.as_str()));
    assert_eq!(pending.actions, teams_mobile::MessageActions::default());
    Ok(())
}
