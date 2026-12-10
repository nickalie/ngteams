//! The host side of `scripts/android-e2e.sh`: the synthetic services that the app on the emulator reaches through
//! `adb reverse`. A host tool only: it is an example of the crate, so it builds with the dev-dependencies
//! (`teams-mock` stays out of every normal dependency) and never goes into the app.
//!
//! It starts:
//! - an own server (`ngteams-server` in-process, SQLite in a temporary directory) behind TLS with a certificate of a
//!   made-up certificate authority, with an administrator, two made-up users, a made-up user whose password must
//!   change, a 1:1 chat that holds two messages the second user sent, and a group chat with [`HISTORY`] messages of
//!   that user, more than one page of the chat service, for the older history;
//! - a second own server with no administrator yet, and its setup code, for the sign-in of the first administrator;
//! - the mock chat service of `teams-mock` (its world of made-up accounts and chats) and its Trouter, for the Microsoft
//!   paths.
//!
//! Then it writes `key=value` lines to `READY_FILE` (the origins, the CA files, the users, the password, the setup
//! code and the control port) and runs until `STOP_FILE` exists or its parent process ends.
//!
//! **The control port** (loopback, plain TCP, which the script maps into the emulator): an e2e test makes the second
//! user act, one line per action, and reads `ok` or `error <why>` back. In the 1:1 chat: `send <text>` sends a
//! message, `picture <caption>` sends a made-up picture after the caption, `type` sends a typing signal, `rich` sends
//! a message with each kind of rich text, `edit <text>` and `delete` change the last message that `send` sent. `chats
//! <n>` makes `n` new group chats with one message each, `rename <topic>` names the history chat again, and `mute`
//! mutes the 1:1 chat for the user, from a second client of the user. Nothing else is taken. Made-up data only;
//! nothing leaves loopback.
//!
//! Usage: `android_e2e_harness READY_FILE STOP_FILE`

#[path = "../tests/support/own_server.rs"]
mod own_server;

#[expect(dead_code, reason = "the harness reads no MRI and sends no plain rich text")]
#[path = "../tests/support/peer.rs"]
mod peer;

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use own_server::{OwnServer, PASSWORD};
use peer::Peer;
use teams_core::engine::Action;
use teams_mock::ChatServiceMock;
use teams_proto::Mri;
use teams_proto::chat::{Code, CodeRun, List, Marks, MessageText, Node, Quote, RichText, Token};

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

fn main() -> Result {
    let mut args = std::env::args_os().skip(1);
    let (Some(ready), Some(stop), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: android_e2e_harness READY_FILE STOP_FILE".into());
    };
    let (ready, stop) = (PathBuf::from(ready), PathBuf::from(stop));
    let parent = std::os::unix::process::parent_id();

    let server = OwnServer::start()?;
    server.add_admin()?;
    let user = server.add_user(USER, "Alex Example")?;
    server.add_user(PEER, "Sam Example")?;
    let casey = server.add_user_to_change(CHANGE, "Casey Example")?;
    let new = OwnServer::start()?;
    let setup_code = new.setup_code()?;
    let peer = Peer::start(&server, PEER, "Sam Example")?;
    let chat = peer.chat_with(&user)?;
    for text in MESSAGES {
        peer.send(&chat, text)?;
    }
    let history = peer.group_with(&[user.as_str(), casey.as_str()], Some(HISTORY_TOPIC))?;
    for at in 0..HISTORY {
        peer.send(&history, &format!("History message {at}"))?;
    }
    let control = TcpListener::bind(("127.0.0.1", 0))?;
    let control_port = control.local_addr()?.port().to_string();
    {
        // the peer lives on the control thread until the process ends
        let mut acts = Acts {
            peer,
            server_users: [user.clone(), casey.clone()],
            chat: chat.clone(),
            history: history.clone(),
            last: None,
            made: 0,
        };
        let me = Peer::start(&server, USER, "Alex Example")?;
        std::thread::spawn(move || serve(&control, &mut acts, &me));
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let mock = runtime.block_on(ChatServiceMock::start())?;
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
            ("control_port", &control_port),
            ("mock_origin", &mock.origin()),
            ("trouter_origin", trouter.origin()),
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

/// What the control port makes the peer do, and what it keeps between the actions.
struct Acts {
    peer: Peer,
    /// The object ids of the user and of Casey, the other people of each new group chat.
    server_users: [String; 2],
    chat: String,
    history: String,
    /// The last message that `send` sent.
    last: Option<String>,
    /// How many group chats `chats` made.
    made: usize,
}

impl Acts {
    fn send(&mut self, text: &str) -> Result {
        let id = self.write(Action::Send {
            conversation: self.chat.clone(),
            text: MessageText::plain(text)?,
        })?;
        self.last = Some(id);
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

    fn chats(&mut self, count: &str) -> Result {
        let others: Vec<Mri> = self
            .server_users
            .iter()
            .map(|other| Mri::new(format!("8:orgid:{other}")))
            .collect();
        for _ in 0..count.parse::<usize>()? {
            self.made += 1;
            let at = self.made;
            let chat = self.write(Action::CreateChat {
                others: others.clone(),
                topic: Some(format!("Made-up chat {at}")),
            })?;
            self.write(Action::Send {
                conversation: chat,
                text: MessageText::plain(&format!("Made-up chat {at} says hello"))?,
            })?;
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

    /// Writes `action` as the peer; the id that the server gave.
    fn write(&self, action: Action) -> Result<String> {
        let done = futures_executor::block_on(self.peer.requests().write(action))?;
        Ok(done.message_id.unwrap_or_default())
    }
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
        let (action, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let done = match action {
            "send" => acts.send(rest),
            "picture" => acts.peer.send_picture(&acts.chat, rest),
            "type" => acts.peer.types(&acts.chat),
            "rich" => acts.rich(),
            "edit" => acts.edit(rest),
            "delete" => acts.delete(),
            "chats" => acts.chats(rest),
            "rename" => acts.rename(rest),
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
            Err(error) => writeln!(reply, "error {error}")?,
        }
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
