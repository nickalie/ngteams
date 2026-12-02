//! The `own` scene of the channel email QA: the real `ngteams-server` binary (TLS with a made-up certificate
//! authority, SQLite) with the made-up users Ada and Bert. Ada makes the team "Made-up crew" with the channel "Mail
//! drop" and puts Bert on it, then stops; Ada's app runs in the sandbox. Bert, a member and a client in the parent,
//! reads the channel's address as the server keeps it after each step.

use std::path::Path;

use ngteams::accounts::Started;
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_core::account::AccountEngine;
use teams_core::{CallFloor, ChannelDraft};
use teams_proto::{
    ChannelEmail, ChannelLayout, ChannelRead, EmailSenders, NewChannel, NewChannelKind, NewTeam, TeamWrite,
};
use ui_sandbox::SandboxResult;

use super::{Target, User, World, child, flows, note};

#[path = "../own_server_binary.rs"]
#[expect(
    dead_code,
    reason = "the own server's tests share this support; this one starts the server and adds users"
)]
mod own_server_binary;
use own_server_binary::{BinaryServer, PASSWORD};

/// The people: user name, display name. Made up.
const ADA: (&str, &str) = ("ada@own.example.test", "Ada Made-Up");
const BERT: (&str, &str) = ("bert@own.example.test", "Bert Made-Up");
const TEAM: &str = "Made-up crew";
const CHANNEL: &str = "Mail drop";

/// An own server's account signed in with its password and started as the app starts it, with no calls.
pub(super) fn own_account(
    dir: &Path,
    (origin, ca): (&str, &str),
    upn: &str,
) -> SandboxResult<Started<MemorySecretStore>> {
    let paths = ngteams::accounts_file::PersonalPaths::new(dir.join("config"), dir.join("data"));
    let setup = ngteams::setup::Setup::new(paths)?;
    let server = ngteams::accounts_file::OwnServer::parse(origin, ca)?;
    let store = MemorySecretStore::new();
    let runtime = ngteams::accounts::runtime()?;
    let account = runtime.block_on(ngteams::signin::add_own(
        &setup,
        upn,
        &server,
        &Secret::new(PASSWORD),
        &store,
    ))?;
    let engine = ngteams::engine::start(&setup.paths, &account, CallFloor::new(), store, true, None)?;
    Ok(Started {
        account,
        engine,
        calls: None,
    })
}

/// Ada's team with the channel [`CHANNEL`], Bert on it; the channel's thread id.
fn make_team(
    runtime: &tokio::runtime::Runtime,
    ada: &AccountEngine<MemorySecretStore>,
    bert_mri: &str,
) -> SandboxResult<String> {
    let written = runtime.block_on(ada.handle.team_write(
        TeamWrite::Create(NewTeam {
            name: TEAM.into(),
            description: "Made-up people".into(),
            first_channel: "General".into(),
            public: false,
        }),
        None,
    ))?;
    let (team, group) = written.created.ok_or("no team made")?;
    let group = group.ok_or("the team has no group")?;
    runtime.block_on(ada.handle.team_write(
        TeamWrite::AddMembers {
            team: team.clone(),
            group: group.clone(),
            members: vec![(teams_proto::Mri::new(bert_mri), teams_proto::TeamRole::Member)],
        },
        None,
    ))?;
    let made = runtime.block_on(ada.handle.create_channel(ChannelDraft {
        channel: NewChannel {
            team,
            group,
            mailbox: None,
            name: CHANNEL.into(),
            description: "Made-up mail".into(),
            kind: NewChannelKind::Standard,
            layout: ChannelLayout::Threads,
        },
        show_by_default: true,
    }))?;
    Ok(made.thread.ok_or("no channel made")?)
}

/// Bert, who reads what the server keeps.
struct Server<'a> {
    bert: &'a AccountEngine<MemorySecretStore>,
    runtime: &'a tokio::runtime::Runtime,
    channel: String,
}

impl World for Server<'_> {
    fn address(&self) -> SandboxResult<Option<(String, String, Vec<String>)>> {
        let read = self
            .runtime
            .block_on(self.bert.handle.channel_data(ChannelRead::Email {
                channel: self.channel.clone(),
            }))?;
        Ok(ChannelEmail::read(&read.0).map(|email| {
            let domains = match &email.senders {
                EmailSenders::Domains(domains) => domains.clone(),
                _ => Vec::new(),
            };
            (email.address.clone(), email.senders.key().to_owned(), domains)
        }))
    }

    fn writes(&self, _method: &str) -> Option<usize> {
        None
    }

    fn last_put(&self) -> Option<serde_json::Value> {
        None
    }

    fn fail_next_read(&self, _status: u16) -> bool {
        false
    }
}

pub fn scene() -> SandboxResult {
    let Some(binary) = own_server_binary::binary()? else {
        let why = "no ngteams-server binary (NGTEAMS_QA_SERVER_BIN, or cargo build -p ngteams-server)";
        if ui_sandbox::required() {
            return Err(why.into());
        }
        super::say(&format!("own: skipped: {why}"));
        return Ok(());
    };
    let Some(sandbox) = super::sandbox()? else {
        return Ok(());
    };
    let dir = tempfile::tempdir()?;
    let server = BinaryServer::start_in(&binary, Some(&dir.path().join("server")), "", &[])?;
    server.add_user(ADA.0, ADA.1)?;
    let bert_oid = server.add_user(BERT.0, BERT.1)?;
    let ca = server.ca_file.to_string_lossy().into_owned();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let ada = own_account(&dir.path().join("ada-maker"), (&server.origin, &ca), ADA.0)?.engine;
    let channel = make_team(&runtime, &ada, &format!("8:orgid:{bert_oid}"))?;
    ada.handle.shutdown();
    note(&format!(
        "own: Ada made the team with the channel {CHANNEL} ({channel}); Bert is a member"
    ));
    let bert = own_account(&dir.path().join("b"), (&server.origin, &ca), BERT.0)?.engine;
    let world = Server {
        bert: &bert,
        runtime: &runtime,
        channel,
    };
    let env = vec![
        (child::ORIGIN_ENV.to_owned(), server.origin.clone()),
        (child::CA_ENV.to_owned(), ca.clone()),
        (child::OWN_UPN_ENV.to_owned(), ADA.0.to_owned()),
    ];
    let outcome = User::start(&sandbox, &dir.path().join("a"), "own", &env).and_then(|mut user| {
        let walked = walk(&mut user, &world);
        user.finish(walked)
    });
    if let Some(evidence) = super::evidence() {
        let _ = std::fs::create_dir_all(&evidence);
        let _ = std::fs::write(evidence.join("qa1198-own-server.log"), server.log());
    }
    bert.handle.shutdown();
    outcome.map_err(|error| format!("{error}{}", sandbox.logs()).into())
}

fn walk(user: &mut User<'_>, world: &Server<'_>) -> SandboxResult {
    user.ask("teams-page")?;
    user.until("the team's channels listed", |state| {
        state["channels"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == CHANNEL))
    })?;
    let target = Target {
        channel: CHANNEL,
        team: TEAM,
        scene: "own",
    };
    for theme in ["light", "dark"] {
        user.theme(theme)?;
        flows(user, world, &target)?;
    }
    Ok(())
}
