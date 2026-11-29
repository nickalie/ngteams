//! The host side of `scripts/android-e2e.sh`: the synthetic services that the app on the emulator reaches through
//! `adb reverse`. A host tool only: it is an example of the crate, so it builds with the dev-dependencies
//! (`teams-mock` stays out of every normal dependency) and never goes into the app.
//!
//! It starts:
//! - an own server (`ngteams-server` in-process, SQLite in a temporary directory) behind TLS with a certificate of a
//!   made-up certificate authority, with an administrator, two made-up users and a 1:1 chat that holds two messages
//!   the second user sent;
//! - the mock chat service of `teams-mock` (its world of made-up accounts and chats) and its Trouter, for the Microsoft
//!   paths.
//!
//! Then it writes `key=value` lines to `READY_FILE` (the origins, the CA file, the users) and runs until `STOP_FILE`
//! exists or its parent process ends. Made-up data only; nothing leaves loopback.
//!
//! Usage: `android_e2e_harness READY_FILE STOP_FILE`

#[expect(dead_code, reason = "the harness asks for no setup code and no password change")]
#[path = "../tests/support/own_server.rs"]
mod own_server;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use own_server::{OwnServer, PASSWORD};
use teams_app::accounts::{self, AccountFiles, PersonalPaths};
use teams_app::signin;
use teams_auth::authz::Region;
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_core::engine::{Action, EngineRequests};
use teams_core::{CallFloor, account};
use teams_mock::ChatServiceMock;
use teams_proto::Mri;
use teams_proto::chat::MessageText;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The user that the app signs in as (in a later part).
const USER: &str = "alex@example.test";
/// The user whose client sends the made-up messages.
const PEER: &str = "sam@example.test";
const MESSAGES: [&str; 2] = ["Hello from the e2e harness", "A second made-up message"];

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
    let peer = Peer::start(&server)?;
    let chat = peer.chat_with(&user)?;
    for text in MESSAGES {
        peer.send(&chat, text)?;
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
            ("user", USER),
            ("peer", PEER),
            ("chat", &chat),
            ("mock_origin", &mock.origin()),
            ("trouter_origin", trouter.origin()),
        ],
    )?;

    while !stop.exists() && std::os::unix::process::parent_id() == parent {
        std::thread::sleep(Duration::from_millis(300));
    }
    drop(trouter);
    drop(mock);
    drop(peer);
    drop(server);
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

/// The client of [`PEER`] on the own server: an engine of `teams-core` with its tokens in memory.
struct Peer {
    requests: EngineRequests,
    engine: Option<account::AccountEngine<MemorySecretStore>>,
    runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl Peer {
    fn start(server: &OwnServer) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let files = AccountFiles::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data")));
        let own = accounts::OwnServer::parse(&server.origin, &server.ca_file.display().to_string())?;
        let store = MemorySecretStore::new();
        let account =
            signin::runtime()?.block_on(signin::add_own(&files, PEER, &own, &Secret::new(PASSWORD), &store))?;
        let region_file = files.paths.region_file(&account).ok_or("the peer's region file")?;
        let parts = account::Account {
            upn: account.id(),
            mri: account.mri().ok_or("the peer's MRI")?.as_str().to_owned(),
            display_name: "Sam Example".to_owned(),
            store_file: files.paths.store_file(&account).ok_or("the peer's store file")?,
            region: Region::load(&region_file)?,
            secrets: store,
            push: true,
            known_names: Vec::new(),
            calls: None,
            read_only: false,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let engine = {
            let _context = runtime.enter();
            account::start_for_cloud(parts, CallFloor::new(), &account.cloud()?)?
        };
        Ok(Self {
            requests: engine.handle.requests(),
            engine: Some(engine),
            runtime,
            _dir: dir,
        })
    }

    /// A new 1:1 chat with the user of object id `other`; its id.
    fn chat_with(&self, other: &str) -> Result<String> {
        let created = futures_executor::block_on(self.requests.write(Action::CreateChat {
            others: vec![Mri::new(format!("8:orgid:{other}"))],
            topic: None,
        }))?;
        Ok(created.message_id.ok_or("the new chat's id")?)
    }

    fn send(&self, chat: &str, text: &str) -> Result {
        let sent = futures_executor::block_on(self.requests.write(Action::Send {
            conversation: chat.to_owned(),
            text: MessageText::plain(text)?,
        }))?;
        sent.message_id.ok_or("the server took no message")?;
        Ok(())
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(engine) = self.engine.take() {
            let _context = self.runtime.enter();
            engine.handle.shutdown();
        }
    }
}
