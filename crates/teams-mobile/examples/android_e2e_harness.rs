//! The host side of `scripts/android-e2e.sh`: the synthetic services that the app on the emulator reaches through
//! `adb reverse`. A host tool only: it is an example of the crate, so it builds with the dev-dependencies
//! (`teams-mock` stays out of every normal dependency) and never goes into the app.
//!
//! It starts:
//! - an own server (`ngteams-server` in-process, SQLite in a temporary directory) behind TLS with a certificate of a
//!   made-up certificate authority, and in front of it a gate on the port that its origin names: the gate forwards
//!   each connection until the control port says `block`, then cuts each one and refuses new ones until `unblock`,
//!   as a network that goes down; with an administrator, two made-up users, a made-up user whose password must
//!   change, a 1:1 chat that holds two messages the second user sent, and a group chat with [`HISTORY`] messages of
//!   that user, more than one page of the chat service, for the older history; and a team of the second user,
//!   [`TEAM`], with the user on it, its channel [`CHANNEL`] and in it a post ([`POST`]) with one reply ([`REPLY`]), its
//!   private channel [`PRIVATE`] with the user in it and its channel [`LATER`] that the user hid; and two more teams
//!   of the second user with the user on them, [`OTHER_TEAM`] and [`QUIET_TEAM`], which the user hid;
//! - a second own server with no administrator yet, and its setup code, for the sign-in of the first administrator;
//! - the mock chat service of `teams-mock` (its world of made-up accounts and chats) and its Trouter, for the Microsoft
//!   paths;
//! - a made-up Entra (`tests/support/fake_entra.rs`) behind TLS with a certificate of a second made-up certificate
//!   authority: the authorize page, sign-in form, token endpoint and authz of the Microsoft 365 sign-in, and a decoy
//!   port off its bound that counts the connections that reach it. Its chat service is the mock's: the Microsoft 365
//!   account that signs in is the mock's lab account a, and its chats load from the mock.
//!
//! Then it writes `key=value` lines to `READY_FILE` (the origins, the CA files, the users, the password, the setup
//! code and the control port) and runs until `STOP_FILE` exists or its parent process ends.
//!
//! **The control port** (loopback, plain TCP, which the script maps into the emulator): an e2e test makes the second
//! user act, one line per action, and reads `ok` or `error <why>` back. In the 1:1 chat: `send <text>` sends a
//! message, `picture <caption>` sends a made-up picture after the caption, `type` sends a typing signal, `rich` sends
//! a message with each kind of rich text, `edit <text>` and `delete` change the last message that `send` sent. `chats
//! <n>` makes `n` new group chats with one message each, `rename <topic>` names the history chat again, and `mute`
//! mutes the 1:1 chat for the user, from a second client of the user. `react <key>` sets the peer's reaction on the
//! last message that a check found. `post <text>` posts in [`CHANNEL`], and `reply <text>` replies to [`POST`] there.
//! `block` and `unblock` close and open the gate. `decoy` answers `ok <n>`: how many connections reached the made-up
//! Entra's decoy port. `chatsvc down` makes the made-up Entra's chat service answer 503, and `chatsvc up` makes it
//! answer again.
//!
//! The checks of the user's writes, each answered once the peer's client sees it (it syncs and looks again for up to
//! `SEEN`, 45 seconds, per wait): in the 1:1 chat, `seen <html>` (a message whose content holds it),
//! `seen-mention <html>` (one that also mentions the peer), `seen-reply <html>` (a reply), `seen-edited <html>` (an
//! edited one), `seen-deleted` (the last message that a check found is deleted), `seen-reaction <key>` and
//! `seen-no-reaction <key>` (the user's reaction on the last message that `send` sent), `seen-once <html>` (exactly one
//! message holds it, also after [`ONCE`]); `seen-chat <topic>|<html>` (a chat of that name with that message);
//! `seen-own <html>` (a chat of the user's second client has a message that holds it). In [`CHANNEL`]:
//! `seen-post <html>` (a post), `seen-thread-reply <html>` (a reply in the thread of [`POST`]) and
//! `seen-channel-mention <html>` (a post that mentions the channel as a channel), `seen-team-mention <html>` (a post
//! that mentions the team as a team) and `seen-post-mention <html>` (a post that mentions the peer). Nothing else is
//! taken.
//! Made-up data only; nothing leaves loopback.
//!
//! Usage: `android_e2e_harness READY_FILE STOP_FILE`

#[path = "../tests/support/own_server.rs"]
mod own_server;

#[expect(
    dead_code,
    reason = "the harness reads neither the made-up Entra's PEM nor its own certificate"
)]
#[path = "../tests/support/fake_entra.rs"]
mod fake_entra;

#[expect(
    dead_code,
    reason = "the harness reads no MRI, sends no plain rich text and adds no member"
)]
#[path = "../tests/support/peer.rs"]
mod peer;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fake_entra::FakeEntra;

use own_server::{OwnServer, PASSWORD};
use peer::Peer;
use teams_auth::cloud::Cloud;
use teams_core::engine::Action;
use teams_mock::ChatServiceMock;
use teams_proto::chat::{Code, CodeRun, List, Marks, MessageText, Node, Quote, RichText, Token};
use teams_proto::{Mri, OwnTeamView};
use teams_store::Message;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The user that the app signs in as.
const USER: &str = "alex@example.test";
/// The user whose password must change at the first sign-in.
const CHANGE: &str = "casey@example.test";
/// The user whose client sends the made-up messages.
const PEER: &str = "sam@example.test";
const MESSAGES: [&str; 2] = ["Hello from the e2e harness", "A second made-up message"];
/// The topic of the group chat of the older history.
const HISTORY_TOPIC: &str = "Made-up history";
/// How many messages the history chat holds: more than one page of the chat service.
const HISTORY: usize = 230;
/// The team of the peer that the user is on.
const TEAM: &str = "Made-up Team";
/// The channel of [`TEAM`] with the made-up post.
const CHANNEL: &str = "Plans";
const POST: &str = "A made-up post from the harness";
const REPLY: &str = "A made-up reply from the harness";
/// The private channel of [`TEAM`], with the user in it.
const PRIVATE: &str = "Made-up Private";
/// The channel of [`TEAM`] that the user hid: it shows only on "See all channels".
const LATER: &str = "Made-up Later";
/// The second team of the peer with the user on it.
const OTHER_TEAM: &str = "Made-up Other Team";
/// The team of the peer that the user hid: it shows under "Hidden teams".
const QUIET_TEAM: &str = "Made-up Quiet Team";

fn main() -> Result {
    let mut args = std::env::args_os().skip(1);
    let (Some(ready), Some(stop), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: android_e2e_harness READY_FILE STOP_FILE".into());
    };
    let (ready, stop) = (PathBuf::from(ready), PathBuf::from(stop));
    let parent = std::os::unix::process::parent_id();

    let front = TcpListener::bind(("127.0.0.1", 0))?;
    let (server, listen) = OwnServer::start_at(Some(front.local_addr()?.port()))?;
    let gate = Gate::start(front, listen);
    server.add_admin()?;
    let user = server.add_user(USER, "Alex Example")?;
    server.add_user(PEER, "Sam Example")?;
    let casey = server.add_user_to_change(CHANGE, "Casey Example")?;
    let new = OwnServer::start()?;
    let setup_code = new.setup_code()?;
    let (peer, chat, history) = seed_chats(&server, &user, &casey)?;
    let entra = Arc::new(FakeEntra::start()?);
    let me = Peer::start(&server, USER, "Alex Example")?;
    let (channel, post) = seed_team(&peer, &me, &user)?;
    let control = TcpListener::bind(("127.0.0.1", 0))?;
    let control_port = control.local_addr()?.port().to_string();
    {
        // the peer lives on the control thread until the process ends
        let mut acts = Acts {
            peer,
            server_users: [user.clone(), casey.clone()],
            chat: chat.clone(),
            history: history.clone(),
            channel: channel.clone(),
            post,
            last: None,
            made: 0,
            found: None,
            gate,
            entra: Arc::clone(&entra),
        };
        std::thread::spawn(move || serve(&control, &mut acts, &me));
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start_for_cloud(Cloud::own(&entra.origin)?))?;
    mock.set_token(teams_mock::LAB_A, fake_entra::MS_ACCESS_TOKEN);
    entra.chat_through(&mock.origin(), teams_mock::LAB_A.trim_start_matches("8:orgid:"));
    let trouter = mock.start_trouter()?;

    write_ready(
        &ready,
        &[
            ("own_origin", server.origin.as_str()),
            ("ca_file", &server.ca_file.display().to_string()),
            ("new_origin", new.origin.as_str()),
            ("new_ca_file", &new.ca_file.display().to_string()),
            ("setup_code", &setup_code),
            ("user", USER),
            ("peer", PEER),
            ("change_user", CHANGE),
            ("password", PASSWORD),
            ("chat", &chat),
            ("history", &history),
            ("history_topic", HISTORY_TOPIC),
            ("team", TEAM),
            ("channel", CHANNEL),
            ("control_port", &control_port),
            ("mock_origin", &mock.origin()),
            ("trouter_origin", trouter.origin()),
            ("entra_origin", &entra.origin),
            ("entra_ca_file", &entra.ca_file.display().to_string()),
            ("entra_decoy_port", &entra.decoy_port.to_string()),
            ("ms_user", fake_entra::MS_USER),
        ],
    )?;

    while !stop.exists() && std::os::unix::process::parent_id() == parent {
        std::thread::sleep(Duration::from_millis(300));
    }
    drop(trouter);
    drop(mock);
    drop(new);
    drop(server);
    Ok(())
}

/// Starts the peer with its 1:1 chat with the user and the group chat of the older history.
fn seed_chats(server: &OwnServer, user: &str, casey: &str) -> Result<(Peer, String, String)> {
    let peer = Peer::start(server, PEER, "Sam Example")?;
    let chat = peer.chat_with(user)?;
    for text in MESSAGES {
        peer.send(&chat, text)?;
    }
    let history = peer.group_with(&[user, casey], Some(HISTORY_TOPIC))?;
    for at in 0..HISTORY {
        peer.send(&history, &format!("History message {at}"))?;
    }
    Ok((peer, chat, history))
}

/// The peer's [`TEAM`] with the user on it, its [`CHANNEL`] and in it [`POST`] with [`REPLY`], its [`PRIVATE`] and
/// [`LATER`], which the user (`me`) hides, then [`OTHER_TEAM`] and [`QUIET_TEAM`], which the user hides: the channel
/// and the post.
fn seed_team(peer: &Peer, me: &Peer, user: &str) -> Result<(String, String)> {
    let (team, group) = peer.make_team(TEAM, &[user])?;
    let channel = peer.make_channel(&team, &group, CHANNEL)?;
    let post = peer.send(&channel, POST)?;
    peer.reply(&channel, &post, REPLY)?;
    peer.make_private_channel(&team, &group, PRIVATE, &[me.mri().as_str()])?;
    let later = peer.make_channel(&team, &group, LATER)?;
    peer.make_team(OTHER_TEAM, &[user])?;
    let (quiet, _) = peer.make_team(QUIET_TEAM, &[user])?;
    let hide = vec![
        OwnTeamView::ChannelInterest {
            channel: later.clone(),
            own: me.mri(),
            shown: false,
        },
        OwnTeamView::ChannelFavorite {
            channel: later,
            general: false,
            shown: false,
        },
        OwnTeamView::HideAll { team: quiet },
    ];
    futures_executor::block_on(me.requests().own_team_view(hide, None))?;
    Ok((channel, post))
}

/// What the control port makes the peer do, and what it keeps between the actions.
struct Acts {
    peer: Peer,
    /// The object ids of the user and of Casey, the other people of each new group chat.
    server_users: [String; 2],
    chat: String,
    history: String,
    /// The thread of [`CHANNEL`].
    channel: String,
    /// The id of [`POST`].
    post: String,
    /// The last message that `send` sent.
    last: Option<String>,
    /// How many group chats `chats` made.
    made: usize,
    /// The last message that a check found.
    found: Option<String>,
    gate: Gate,
    entra: Arc<FakeEntra>,
}

/// How long a check waits for the peer to see a write: less than the test's wait for the answer, so it gets the why.
const SEEN: Duration = Duration::from_secs(45);
/// How long `seen-once` waits after the first copy for a second one: more than one try of the outbox.
const ONCE: Duration = Duration::from_secs(10);

impl Acts {
    fn send(&mut self, text: &str) -> Result {
        self.last = Some(self.peer.send(&self.chat, text)?);
        Ok(())
    }

    fn rich(&self) -> Result {
        let mention = Mri::new(format!("8:orgid:{}", self.server_users[0]));
        let text = RichText {
            nodes: rich_nodes(),
            truncated: false,
        };
        self.write(Action::Send {
            conversation: self.chat.clone(),
            text: MessageText::new(text, [("0".to_owned(), mention)])?,
        })?;
        Ok(())
    }

    fn edit(&self, text: &str) -> Result {
        self.write(Action::Edit {
            conversation: self.chat.clone(),
            message_id: self.last.clone().ok_or("no message to edit")?,
            text: MessageText::plain(text)?,
        })?;
        Ok(())
    }

    fn delete(&self) -> Result {
        self.write(Action::Delete {
            conversation: self.chat.clone(),
            message_id: self.last.clone().ok_or("no message to delete")?,
        })?;
        Ok(())
    }

    fn react(&self, key: &str) -> Result {
        self.write(Action::React {
            conversation: self.chat.clone(),
            message_id: self.found.clone().ok_or("no message was found before")?,
            key: key.to_owned(),
        })?;
        Ok(())
    }

    fn chats(&mut self, count: &str) -> Result {
        let others = self.server_users.each_ref().map(String::as_str);
        for _ in 0..count.parse::<usize>()? {
            self.made += 1;
            let at = self.made;
            let chat = self.peer.group_with(&others, Some(&format!("Made-up chat {at}")))?;
            self.peer.send(&chat, &format!("Made-up chat {at} says hello"))?;
        }
        Ok(())
    }

    fn rename(&self, topic: &str) -> Result {
        self.write(Action::RenameChat {
            conversation: self.history.clone(),
            topic: topic.to_owned(),
        })?;
        Ok(())
    }

    /// The user's MRI.
    fn user(&self) -> String {
        format!("8:orgid:{}", self.server_users[0])
    }

    /// Waits until the peer's store holds a message of `chat` that `wanted` takes, syncing it first each time; it is
    /// then the message that a later check names.
    fn seen(&mut self, chat: &str, wanted: impl Fn(&Message) -> bool) -> Result {
        let deadline = Instant::now() + SEEN;
        let requests = self.peer.requests().clone();
        loop {
            let _ = futures_executor::block_on(requests.sync_conversation(chat.to_owned()));
            let page = futures_executor::block_on(requests.messages(chat.to_owned(), None, 50))?;
            if let Some(found) = page.messages.iter().find(|message| wanted(message)) {
                self.found = Some(found.id.clone());
                return Ok(());
            }
            if Instant::now() > deadline {
                let newest: Vec<&str> = page
                    .messages
                    .iter()
                    .rev()
                    .take(3)
                    .map(|message| message.content.as_str())
                    .collect();
                return Err(format!("the peer did not see it; its newest messages: {newest:?}").into());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Answers one check of the user's writes (see the module docs).
    fn check(&mut self, action: &str, rest: &str) -> Result {
        let chat = self.chat.clone();
        let peer = self.peer.mri();
        match action {
            "seen" => self.seen(&chat, |message| message.content.contains(rest)),
            "seen-mention" => self.seen(&chat, |message| {
                message.content.contains(rest)
                    && message
                        .properties
                        .as_deref()
                        .is_some_and(|properties| properties.contains(&peer))
            }),
            "seen-reply" => self.seen(&chat, |message| {
                message.content.contains(rest) && message.content.contains("schema.skype.com/Reply")
            }),
            "seen-edited" => self.seen(&chat, |message| {
                message.edit_time.is_some() && message.content.contains(rest)
            }),
            "seen-deleted" => {
                let found = self.found.clone().ok_or("no message was found before")?;
                self.seen(&chat, |message| message.id == found && message.delete_time.is_some())
            }
            "seen-reaction" | "seen-no-reaction" => self.reacted(rest, action == "seen-reaction"),
            "seen-once" => self.seen_once(rest),
            "seen-chat" => self.seen_chat(rest),
            "seen-post" => self.seen_in_channel(None, |message| message.content.contains(rest)),
            "seen-thread-reply" => {
                let post = self.post.clone();
                self.seen_in_channel(Some(&post), |message| message.content.contains(rest))
            }
            "seen-channel-mention" => self.seen_in_channel(None, |message| {
                message.content.contains(rest) && mentions(message, r#"mentionType\":\"channel"#)
            }),
            "seen-team-mention" => self.seen_in_channel(None, |message| {
                message.content.contains(rest) && mentions(message, r#"mentionType\":\"team"#)
            }),
            "seen-post-mention" => self.seen_in_channel(None, |message| {
                message.content.contains(rest) && mentions(message, &peer)
            }),
            _ => Err(format!("unknown check {action}").into()),
        }
    }

    /// Waits until the peer sees a message that holds `needle`, then waits [`ONCE`] more and fails if two hold it.
    fn seen_once(&mut self, needle: &str) -> Result {
        let chat = self.chat.clone();
        self.seen(&chat, |message| message.content.contains(needle))?;
        std::thread::sleep(ONCE);
        let requests = self.peer.requests().clone();
        let _ = futures_executor::block_on(requests.sync_conversation(chat.clone()));
        let page = futures_executor::block_on(requests.messages(chat, None, 50))?;
        let copies = page
            .messages
            .iter()
            .filter(|message| message.delete_time.is_none() && message.content.contains(needle))
            .count();
        if copies == 1 {
            Ok(())
        } else {
            Err(format!("the peer has {copies} messages that hold it").into())
        }
    }

    /// Waits until the user's reaction `key` on the last message that `send` sent is set (`on`) or taken back.
    fn reacted(&self, key: &str, on: bool) -> Result {
        let last = self.last.clone().ok_or("no message was sent")?;
        let user = self.user();
        let requests = self.peer.requests().clone();
        let deadline = Instant::now() + SEEN;
        loop {
            let _ = futures_executor::block_on(requests.sync_conversation(self.chat.clone()));
            let reactions = futures_executor::block_on(requests.reactions(self.chat.clone(), last.clone()))?;
            if reactions
                .iter()
                .any(|reaction| reaction.key == key && reaction.user == user)
                == on
            {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(format!("the reaction {key} is not {}", if on { "set" } else { "taken back" }).into());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Waits for a message that `wanted` takes in the harness's channel: a reply in the thread of `post`, else a post of
    /// its own. The store keeps both in the channel, a reply under its post.
    fn seen_in_channel(&mut self, post: Option<&str>, wanted: impl Fn(&Message) -> bool) -> Result {
        let channel = self.channel.clone();
        self.seen(&channel, wanted)?;
        let found = self.found.clone().ok_or("no message was found")?;
        let roots = futures_executor::block_on(self.peer.requests().reply_roots(channel))?;
        let root = roots
            .iter()
            .find(|(id, _)| *id == found)
            .map_or(found.as_str(), |(_, root)| root.as_str());
        if root == post.unwrap_or(&found) {
            Ok(())
        } else {
            Err(format!("the message is under the post {root}, not where it was looked for").into())
        }
    }

    /// Waits until the peer has a chat named as `rest` says before its `|`, with a message that holds what follows.
    fn seen_chat(&mut self, rest: &str) -> Result {
        let (topic, needle) = rest.split_once('|').ok_or("seen-chat <topic>|<html>")?;
        let requests = self.peer.requests().clone();
        let deadline = Instant::now() + SEEN;
        loop {
            let _ = futures_executor::block_on(requests.sync());
            let chats = futures_executor::block_on(requests.conversations(1000))?;
            if let Some(chat) = chats.into_iter().find(|chat| chat.topic.as_deref() == Some(topic)) {
                return self.seen(&chat.id, |message| message.content.contains(needle));
            }
            if Instant::now() > deadline {
                return Err(format!("the peer has no chat {topic}").into());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// `down` or `up`: the made-up Entra's chat service answers 503, or answers again.
    fn chat_service(&self, state: &str) -> Result {
        match state {
            "down" => self.entra.chat_service_answers(false),
            "up" => self.entra.chat_service_answers(true),
            _ => return Err(format!("chatsvc takes down or up, not {state}").into()),
        }
        Ok(())
    }

    /// Writes `action` as the peer.
    fn write(&self, action: Action) -> Result {
        futures_executor::block_on(self.peer.requests().write(action))?;
        Ok(())
    }
}

/// Whether the mentions of `message` hold `needle`.
fn mentions(message: &Message, needle: &str) -> bool {
    message
        .properties
        .as_deref()
        .is_some_and(|properties| properties.contains(needle))
}

/// One message with each kind of rich text: marks, a link, inline code, a mention of the user, an emoji, a quote, a
/// list and a block of code.
fn rich_nodes() -> Vec<Node> {
    let text = |text: &str, marks: Marks| Node::Text {
        text: text.to_owned(),
        marks,
    };
    vec![
        Node::Paragraph(vec![
            text("Bold words", Marks::BOLD),
            text(", ", Marks::NONE),
            text("italic words", Marks::ITALIC),
            text(", ", Marks::NONE),
            Node::Link {
                href: "https://example.test/made-up-link".to_owned(),
                children: vec![text("a made-up link", Marks::NONE)],
            },
            text(", ", Marks::NONE),
            text("inline_code()", Marks::CODE),
            text(" and ", Marks::NONE),
            Node::Mention {
                item_id: "0".to_owned(),
                text: "Alex Example".to_owned(),
            },
            text(" \u{1f389}", Marks::NONE),
        ]),
        Node::Quote(Quote {
            body: vec![Node::Paragraph(vec![text("A made-up quote", Marks::NONE)])],
            ..Quote::default()
        }),
        Node::List(List {
            ordered: false,
            start: 1,
            items: vec![
                vec![text("First made-up item", Marks::NONE)],
                vec![text("Second made-up item", Marks::NONE)],
            ],
        }),
        Node::Code(Code {
            language: None,
            runs: vec![CodeRun {
                text: "let made_up = 1;".to_owned(),
                token: Token::Plain,
            }],
        }),
    ]
}

/// Waits until a chat of `me`, the user's second client, has a message that holds `needle`.
fn seen_own(me: &Peer, needle: &str) -> Result {
    let requests = me.requests().clone();
    let deadline = Instant::now() + SEEN;
    loop {
        let _ = futures_executor::block_on(requests.sync());
        for chat in futures_executor::block_on(requests.conversations(1000))? {
            let _ = futures_executor::block_on(requests.sync_conversation(chat.id.clone()));
            let page = futures_executor::block_on(requests.messages(chat.id, None, 50))?;
            if page.messages.iter().any(|message| message.content.contains(needle)) {
                return Ok(());
            }
        }
        if Instant::now() > deadline {
            return Err("no chat of the user's second client has it".into());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Takes the control connections one after the other (see the module docs).
fn serve(control: &TcpListener, acts: &mut Acts, me: &Peer) {
    for stream in control.incoming().flatten() {
        if let Err(error) = answer(stream, acts, me) {
            eprintln!("android_e2e_harness: a control connection failed: {error}");
        }
    }
}

/// Carries out each line of one control connection and answers it. `me` is the second client of the user.
fn answer(stream: TcpStream, acts: &mut Acts, me: &Peer) -> Result {
    let mut reply = stream.try_clone()?;
    for line in BufReader::new(stream).lines() {
        let line = line?;
        eprintln!("android_e2e_harness: control: {line}");
        let (action, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        if action == "decoy" {
            writeln!(reply, "ok {}", acts.entra.decoy_hits())?;
            continue;
        }
        let done = match action {
            "send" => acts.send(rest),
            "picture" => acts.peer.send_picture(&acts.chat, rest),
            "post" => acts.peer.send(&acts.channel, rest).map(drop),
            "reply" => acts.peer.reply(&acts.channel, &acts.post, rest).map(drop),
            "type" => acts.peer.types(&acts.chat),
            "rich" => acts.rich(),
            "edit" => acts.edit(rest),
            "delete" => acts.delete(),
            "chats" => acts.chats(rest),
            "rename" => acts.rename(rest),
            "chatsvc" => acts.chat_service(rest),
            "react" => acts.react(rest),
            "seen-own" => seen_own(me, rest),
            "block" => {
                acts.gate.block();
                Ok(())
            }
            "unblock" => {
                acts.gate.unblock();
                Ok(())
            }
            check if check.starts_with("seen") => acts.check(check, rest),
            "mute" => futures_executor::block_on(me.requests().write(Action::MuteChat {
                conversation: acts.chat.clone(),
                muted: true,
            }))
            .map(drop)
            .map_err(Into::into),
            _ => Err(format!("unknown action {action}").into()),
        };
        match done {
            Ok(()) => writeln!(reply, "ok")?,
            Err(error) => {
                eprintln!("android_e2e_harness: control: {action} failed: {error}");
                writeln!(reply, "error {error}")?;
            }
        }
    }
    Ok(())
}

/// The gate in front of the own server (see the module docs).
struct Gate {
    blocked: Arc<AtomicBool>,
    /// Each forwarded connection by its number: the app's side and the server's.
    live: Arc<Mutex<HashMap<u64, (TcpStream, TcpStream)>>>,
}

impl Gate {
    /// Forwards each connection of `front` to `server` on threads of its own.
    fn start(front: TcpListener, server: SocketAddr) -> Self {
        let gate = Self {
            blocked: Arc::default(),
            live: Arc::default(),
        };
        let (blocked, live) = (Arc::clone(&gate.blocked), Arc::clone(&gate.live));
        let numbers = AtomicU64::new(0);
        std::thread::spawn(move || {
            for app in front.incoming().flatten() {
                if blocked.load(Ordering::SeqCst) {
                    let _ = app.shutdown(Shutdown::Both);
                    continue;
                }
                let Ok(to) = TcpStream::connect(server) else {
                    continue;
                };
                let number = numbers.fetch_add(1, Ordering::SeqCst);
                if let Err(error) = forward(number, app, to, &live) {
                    eprintln!("android_e2e_harness: the gate did not forward a connection: {error}");
                }
            }
        });
        gate
    }

    /// Cuts each connection and refuses new ones.
    fn block(&self) {
        self.blocked.store(true, Ordering::SeqCst);
        let cut: Vec<(TcpStream, TcpStream)> = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .map(|(_, pair)| pair)
            .collect();
        for (app, server) in cut {
            let _ = app.shutdown(Shutdown::Both);
            let _ = server.shutdown(Shutdown::Both);
        }
    }

    fn unblock(&self) {
        self.blocked.store(false, Ordering::SeqCst);
    }
}

/// Copies `app` to `server` and back on two threads, until either side ends; the pair is live until then.
fn forward(
    number: u64,
    app: TcpStream,
    server: TcpStream,
    live: &Arc<Mutex<HashMap<u64, (TcpStream, TcpStream)>>>,
) -> std::io::Result<()> {
    live.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(number, (app.try_clone()?, server.try_clone()?));
    let copies = [(app.try_clone()?, server.try_clone()?), (server, app)];
    for (mut from, mut to) in copies {
        let live = Arc::clone(live);
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut from, &mut to);
            let _ = to.shutdown(Shutdown::Both);
            let _ = from.shutdown(Shutdown::Both);
            live.lock().unwrap_or_else(PoisonError::into_inner).remove(&number);
        });
    }
    Ok(())
}

/// Writes the lines to a file next to `ready`, then renames it: the script never reads a part of the file.
fn write_ready(ready: &Path, lines: &[(&str, &str)]) -> Result {
    let mut text = String::new();
    for (key, value) in lines {
        writeln!(text, "{key}={value}")?;
    }
    let partial = ready.with_extension("partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, ready)?;
    Ok(())
}
