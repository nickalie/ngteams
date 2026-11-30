//! The host side of `scripts/android-e2e.sh`: the synthetic services that the app on the emulator reaches through
//! `adb reverse`. A host tool only: it is an example of the crate, so it builds with the dev-dependencies
//! (`teams-mock` stays out of every normal dependency) and never goes into the app.
//!
//! It starts:
//! - an own server (`ngteams-server` in-process, SQLite in a temporary directory) behind TLS with a certificate of a
//!   made-up certificate authority, with an administrator, two made-up users, a made-up user whose password must
//!   change, and a 1:1 chat that holds two messages the second user sent;
//! - a second own server with no administrator yet, and its setup code, for the sign-in of the first administrator;
//! - the mock chat service of `teams-mock` (its world of made-up accounts and chats) and its Trouter, for the Microsoft
//!   paths.
//!
//! Then it writes `key=value` lines to `READY_FILE` (the origins, the CA files, the users, the password and the setup
//! code) and runs until `STOP_FILE`
//! exists or its parent process ends. Made-up data only; nothing leaves loopback.
//!
//! Usage: `android_e2e_harness READY_FILE STOP_FILE`

#[path = "../tests/support/own_server.rs"]
mod own_server;

#[expect(dead_code, reason = "the harness sends no typing notice")]
#[path = "../tests/support/peer.rs"]
mod peer;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use own_server::{OwnServer, PASSWORD};
use peer::Peer;
use teams_mock::ChatServiceMock;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The user that the app signs in as.
const USER: &str = "alex@example.test";
/// The user whose password must change at the first sign-in.
const CHANGE: &str = "casey@example.test";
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
    server.add_user_to_change(CHANGE, "Casey Example")?;
    let new = OwnServer::start()?;
    let setup_code = new.setup_code()?;
    let peer = Peer::start(&server, PEER, "Sam Example")?;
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
            ("new_origin", new.origin.as_str()),
            ("new_ca_file", &new.ca_file.display().to_string()),
            ("setup_code", &setup_code),
            ("user", USER),
            ("peer", PEER),
            ("change_user", CHANGE),
            ("password", PASSWORD),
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
    drop(new);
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
