//! The marks on the rows of the control socket's `messages` (`ctl::reads`), through the real protocol and server, over
//! lab account a's engine on the mock chat service (`teams-mock`, loopback only): a bot's and an outgoing webhook's
//! sender, the system lines of a 1:1 and a group chat, reactions of several kinds with the account's own, a message
//! that a tenant policy blocked and a link's preview ([`ctl_marks_seed`]); and the one [`BOT_READ`] that all the bot reads of one answer
//! share. Every id, name and text is made up.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

mod ctl_marks_seed;
#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ctl_marks_seed::{FILE_TYPE_BLOCKED, HOOK_NAME, LINK, LINK_DESCRIPTION, LINK_TITLE, Posted, post};
use ctl_support::{WAIT, ask, connect, quit};
use gpui::TestAppContext;
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::ctl::reads::BOT_READ;
use ngteams::setup::Setup;
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineOptions, Parts};
use teams_core::{CallFloor, Outbox};
use teams_ctl::protocol::{LinkRow, MessageRow, ReactionRow, Request, Response};
use teams_mock::{AB_CHAT, ABC_CHAT, CHANNEL, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, MIDDLE_TIER_BASE, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};

const UPN: &str = "bot-a@lab.example.test";
const OTHER_BOT: (&str, &str) = ("28:00000000-0000-4000-8000-00000000f10f", "Another bot");

struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

fn started(handle: engine::EngineHandle) -> Started<MemorySecretStore> {
    let mut account = PersonalAccount::new(UPN, LAB_A.strip_prefix("8:orgid:").unwrap(), TENANT).unwrap();
    account.name = Some("bot-a".to_owned());
    let session = Session::new(
        UPN,
        MemorySecretStore::new(),
        TokenClient::new(EntraConfig::teams_native().with_authority("http://127.0.0.1:9/")).unwrap(),
        AuthzClient::with_endpoint("http://127.0.0.1:9/authz").unwrap(),
        Region::default(),
    );
    Started {
        account,
        engine: AccountEngine {
            handle,
            session: Arc::new(session),
        },
        calls: None,
    }
}

/// a's app on `mock`, reached at `origin`, synced, serving its control socket at `socket`.
fn launch(cx: &TestAppContext, mock: &ChatServiceMock, origin: &str, dir: &Path, socket: &Path) {
    let http = || {
        let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
        HttpTransport::with_mock_origin(tokens, CHAT_BASE, origin).unwrap()
    };
    let handle = engine::start(Parts {
        calls: None,
        store: Store::open(&dir.join("a.sqlite")).unwrap(),
        client: Arc::new(Client::new(
            http()
                .with_csa(CSA_BASE)
                .unwrap()
                .with_middle_tier(MIDDLE_TIER_BASE)
                .unwrap(),
        )),
        outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
        push: None,
        options: EngineOptions::default(),
        known_names: Vec::new(),
    })
    .unwrap();
    handle.requests().sync().blocking_wait().unwrap();
    let launch = Launch {
        first: started(handle),
        others: Vec::new(),
        settings: app::settings(SettingsFile::new(dir.join("settings.toml")), None),
        bus: Err(BusError::NotGiven),
        sign_in_again: Rc::new(|_| Rc::new(|_| {})),
        runner: Runner {
            setup: Setup::new(PersonalPaths::new(dir.join("config"), dir.join("data"))).unwrap(),
            floor: CallFloor::new(),
            devices: None,
        },
        read_only: false,
        trace: Arc::new(ViewTrace::off()),
        ctl: Some(socket.to_path_buf()),
    };
    assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
    cx.run_until_parked();
}

fn messages(cx: &TestAppContext, socket: &Path, chat: &str) -> Vec<MessageRow> {
    messages_before(cx, socket, chat, None)
}

fn messages_before(cx: &TestAppContext, socket: &Path, chat: &str, before: Option<&str>) -> Vec<MessageRow> {
    let request = Request::Messages {
        chat: chat.to_owned(),
        limit: None,
        before: before.map(str::to_owned),
        since: None,
        until: None,
    };
    match ask(cx, socket, None, request).unwrap() {
        Response::Messages { messages, .. } => messages,
        other => panic!("not messages: {other:?}"),
    }
}

fn row<'r>(rows: &'r [MessageRow], id: &str) -> &'r MessageRow {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no message {id}: {rows:#?}"))
}

fn check_chat(rows: &[MessageRow], posted: &Posted) {
    let alert = row(rows, &posted.alert);
    assert!(alert.bot && !alert.app && !alert.system, "{alert:?}");
    assert_eq!(alert.sender_name.as_deref(), Some("Workflows"));
    let reaction = |key: &str, count, mine| ReactionRow {
        reaction: key.to_owned(),
        count,
        mine,
    };
    assert_eq!(
        alert.reactions,
        [reaction("like", 2, true), reaction("heart", 1, false)]
    );
    for (id, text) in &posted.lines()[..3] {
        let line = row(rows, id);
        assert_eq!((line.text.as_str(), line.system), (*text, true), "{line:?}");
        assert!(
            !line.bot && line.reactions.is_empty() && line.links.is_empty(),
            "{line:?}"
        );
    }
    let blocked = row(rows, &posted.blocked);
    assert_eq!(blocked.policy.as_deref(), Some(FILE_TYPE_BLOCKED));
    assert!(!blocked.system && !blocked.bot && !blocked.edited, "{blocked:?}");
    let deleted = row(rows, &posted.deleted);
    assert!(deleted.deleted && !deleted.edited, "{deleted:?}");
    let linked = row(rows, &posted.linked);
    assert_eq!(
        linked.links,
        [LinkRow {
            url: LINK.to_owned(),
            title: LINK_TITLE.to_owned(),
            description: Some(LINK_DESCRIPTION.to_owned()),
        }]
    );
    assert_eq!(linked.policy, None);
    for plain in [blocked, linked] {
        assert!(plain.reactions.is_empty() && !plain.app, "{plain:?}");
    }
    // the chat view tells a transcript by its call's recording's card when the recording holds it
    assert!(rows.iter().all(|row| row.id != posted.held_transcript), "{rows:#?}");
    row(rows, &posted.recording);
    row(rows, &posted.lone_transcript);
}

#[test]
fn messages_mark_bots_apps_system_lines_reactions_policy_and_links() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
    let posted = post(&mock);
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("run").join("ngteams").join("ctl.sock");
    let cx = TestAppContext::single();
    launch(&cx, &mock, &mock.origin(), dir.path(), &socket);

    check_chat(&messages(&cx, &socket, AB_CHAT), &posted);
    let older = messages_before(&cx, &socket, AB_CHAT, Some(&posted.recording));
    row(&older, &posted.linked);
    assert!(
        older.iter().all(|row| row.id != posted.held_transcript),
        "a page below the recording still knows it: {older:#?}"
    );

    let group = messages(&cx, &socket, ABC_CHAT);
    for (id, text) in &posted.lines()[3..] {
        let line = row(&group, id);
        assert_eq!((line.text.as_str(), line.system), (*text, true), "{line:?}");
    }

    // the hook is found once the team is known: the Teams list's read, as in the app
    let teams = ask(&cx, &socket, None, Request::Teams).unwrap();
    assert!(matches!(teams, Response::Teams { .. }), "{teams:?}");
    let channel = messages(&cx, &socket, CHANNEL);
    assert!(
        channel.iter().all(|row| row.id != posted.channel_event),
        "a channel's own event is no row: {channel:#?}"
    );
    assert!(
        channel.iter().all(|row| row.id != posted.channel_transcript),
        "the channel view draws no transcript card: {channel:#?}"
    );
    let hook = row(&channel, &posted.hook);
    assert!(hook.bot && hook.app && !hook.system, "{hook:?}");
    assert_eq!(
        (hook.sender_name.as_deref(), hook.text.as_str()),
        (Some(HOOK_NAME), "Build 42 passed.")
    );
    quit(&cx);
}

#[test]
fn the_bot_reads_of_one_answer_share_one_bound() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
    let front = mock.start_front().unwrap();
    let posted = post(&mock);
    let other = mock
        .add_message(AB_CHAT, OTHER_BOT, "RichText/Html", "<p>a made-up note</p>")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("run").join("ngteams").join("ctl.sock");
    let cx = TestAppContext::single();
    launch(&cx, &mock, front.origin(), dir.path(), &socket);

    let apps = mock.hold(|target| target.contains("/apps/"));
    let asking = {
        let socket = socket.clone();
        let request = Request::Messages {
            chat: AB_CHAT.to_owned(),
            limit: None,
            before: None,
            since: None,
            until: None,
        };
        std::thread::spawn(move || connect(&socket).unwrap().request(None, request))
    };
    let start = Instant::now();
    while !apps.wait_entered(Duration::from_millis(5)) {
        cx.run_until_parked();
        assert!(start.elapsed() < WAIT, "no bot's app was read");
    }
    cx.executor().advance_clock(BOT_READ);
    // well short of the mock's own release of a held read
    let spent = Instant::now();
    while !asking.is_finished() {
        cx.run_until_parked();
        assert!(
            spent.elapsed() < Duration::from_secs(10),
            "the second bot's read waited a bound of its own"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let rows = match asking.join().unwrap().unwrap() {
        Response::Messages { messages, .. } => messages,
        other => panic!("not messages: {other:?}"),
    };
    for id in [&posted.alert, &other] {
        let bot = row(&rows, id);
        assert!(bot.bot && !bot.app, "{bot:?}");
    }
    drop(apps);
    quit(&cx);
}
