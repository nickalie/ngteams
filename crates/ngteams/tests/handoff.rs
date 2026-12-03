//! A second launch, or a Teams link, handed to the app already running (`ngteams::handoff`), and `open-link` in its
//! server (`ctl::links`): through the real protocol and server, over lab account a's engine on the mock (`teams-mock`,
//! no push channel and no calling), every socket in a temp dir. The app shows calls, but a meeting link only opens its
//! pre-join: nothing is joined or sent. Every link and id is made up or the mock's own.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::io::BufReader;
#[expect(
    dead_code,
    reason = "this fixture serves control requests instead of connecting a raw client"
)]
#[path = "support/transport.rs"]
mod transport;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use transport::Listener;

use clap::Parser as _;
use ctl_support::{ask, pump_until, pumped_advancing, quit};
use gpui::{Entity, TestAppContext};
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::calling::PersonalCalls;
use ngteams::cli::Cli;
use ngteams::ctl::links::Link;
use ngteams::handoff::{self, HandOff};
use ngteams::setup::Setup;
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineHandle, EngineOptions, Parts};
use teams_core::{CallFloor, Outbox};
use teams_ctl::protocol::{
    ErrorCode, Hello, Outcome as Answered, PROTOCOL_VERSION, Request, Response, ResponseLine, View, WindowState,
};
use teams_ctl::{ClientError, LineReader, RequestLine, Timeouts, codec};
use teams_mock::{
    AB_CHAT, ABC_CHAT, AC_CHAT, CHAT_BASE, CSA_BASE, ChatServiceMock, ECHO, LAB_A, LAB_B, MIDDLE_TIER_BASE,
    TEAM_CHANNEL,
};
use teams_proto::{Author, Client, Credentials, HttpTransport, MeetingInfo, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::calls::Prejoin;
use teams_ui::{Calls, SettingsFile, ViewTrace};

const UPN: &str = "bot-a@lab.example.test";
const UPN_B: &str = "bot-b@lab.example.test";
/// The made-up meeting's chat, its organizer and tenant.
const THREAD: &str = "19:meeting_SyntheticHandoff@thread.v2";
const ORGANIZER: &str = "00000000-0000-4000-8000-00000000000b";
const TENANT: &str = "00000000-0000-4000-8000-000000000001";
/// Its join link's path and `context` (percent-encoded `{"Tid":…,"Oid":…}`).
const PATH: &str = "/l/meetup-join/19%3ameeting_SyntheticHandoff%40thread.v2/0";
const CONTEXT: &str = "?context=%7b%22Tid%22%3a%2200000000-0000-4000-8000-000000000001%22%2c%22Oid%22%3a%2200000000-0000-4000-8000-00000000000b%22%7d";

fn msteams_link() -> String {
    format!("msteams:{PATH}{CONTEXT}")
}

fn https_link() -> String {
    format!("https://teams.microsoft.com{PATH}{CONTEXT}")
}

fn cli(args: &[&str]) -> Cli {
    Cli::try_parse_from(std::iter::once("ngteams").chain(args.iter().copied())).unwrap()
}

/// Where an app under `dir` serves its control socket.
fn socket_of(dir: &Path) -> PathBuf {
    dir.join("run/ngteams/ctl.sock")
}

/// a's token, as the mock hands it out.
struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

/// The mock, and the app of lab account a on it serving its control socket.
struct Running {
    socket: PathBuf,
    desktop: Entity<teams_ui::Desktop>,
    cx: TestAppContext,
    mock: ChatServiceMock,
    _dir: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
}

impl Running {
    /// a's app on the mock under a temp dir, showing calls when `calls`.
    fn start(calls: bool) -> Self {
        Self::start_in(tempfile::tempdir().unwrap(), calls)
    }

    /// a's app on the mock under `dir`, serving at [`socket_of`] it.
    fn start_in(dir: tempfile::TempDir, calls: bool) -> Self {
        Self::start_accounts(dir, calls, None, None)
    }

    /// a's app, a's engine catching up at its start as the read-only mode's does: its first catch-up comes.
    fn start_polled() -> Self {
        Self::start_accounts(
            tempfile::tempdir().unwrap(),
            false,
            None,
            Some(Duration::from_secs(3600)),
        )
    }

    /// The app of a and of b, b's sign-in of tenant `b_tenant`, a shown.
    fn start_with_b(b_tenant: &str) -> Self {
        Self::start_accounts(tempfile::tempdir().unwrap(), false, Some(b_tenant), None)
    }

    /// a's app, and b's when `b_tenant` names its tenant, on the mock under `dir`; a's engine polls each `poll`.
    fn start_accounts(dir: tempfile::TempDir, calls: bool, b_tenant: Option<&str>, poll: Option<Duration>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(ChatServiceMock::start()).unwrap();
        let handle = {
            let _entered = runtime.enter();
            engine_polled(&mock, &dir, LAB_A, "bot-a", poll)
        };
        let others = b_tenant.map_or_else(Vec::new, |tenant| {
            let _entered = runtime.enter();
            vec![started_as(engine_of(&mock, &dir, LAB_B, "bot-b"), UPN_B, LAB_B, tenant)]
        });
        let socket = socket_of(dir.path());
        let cx = TestAppContext::single();
        let calls = calls.then(|| PersonalCalls {
            ringer: None,
            sounds: None,
            echo: Mri::new(ECHO),
            video: None,
            camera: None,
            devices: None,
            noise: teams_media::processing::NoiseControl::default(),
        });
        let launch = Launch {
            first: Started {
                calls,
                ..started(handle)
            },
            others,
            settings: app::settings(SettingsFile::new(dir.path().join("settings.toml")), None),
            bus: Err(BusError::NotGiven),
            sign_in_again: Rc::new(|_| Rc::new(|_| {})),
            runner: Runner {
                setup: Setup::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data"))).unwrap(),
                floor: CallFloor::new(),
                devices: None,
            },
            read_only: false,
            trace: Arc::new(ViewTrace::off()),
            ctl: Some(socket.clone()),
        };
        let Ok(launched) = cx.update(|cx| app::launch(cx, launch)) else {
            panic!("the window opens");
        };
        cx.run_until_parked();
        Self {
            socket,
            desktop: launched.desktop,
            cx,
            mock,
            _dir: dir,
            _runtime: runtime,
        }
    }

    /// `request` handed off to the app from a thread of its own, the test thread stepping GPUI.
    fn handed(&self, request: Request) -> HandOff {
        let socket = self.socket.clone();
        // the clock goes on: a channel's link waits on an app timer for the first read of the teams
        pumped_advancing(&self.cx, Duration::from_millis(10), move || {
            handoff::hand_off(&socket, request, handoff::TIMEOUTS)
        })
    }

    fn ask(&self, request: Request) -> Result<Response, ClientError> {
        ask(&self.cx, &self.socket, None, request)
    }

    fn ask_as(&self, account: &str, request: Request) -> Result<Response, ClientError> {
        ask(&self.cx, &self.socket, Some(account), request)
    }

    /// The meeting pre-join showing, if one does.
    fn prejoin(&self) -> Option<Prejoin> {
        self.cx.read(|cx| calls(cx).read(cx).prejoin().cloned())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// a's calls.
fn calls(cx: &gpui::App) -> Entity<Calls> {
    app::bridges(cx)[0].read(cx).models().calls.clone()
}

/// The engine of lab account `mri`, named `name`, on the mock without a push channel or calling.
fn engine_of(mock: &ChatServiceMock, dir: &tempfile::TempDir, mri: &str, name: &str) -> EngineHandle {
    engine_polled(mock, dir, mri, name, None)
}

/// [`engine_of`], catching up at its start and then each `poll`, when given.
fn engine_polled(
    mock: &ChatServiceMock,
    dir: &tempfile::TempDir,
    mri: &str,
    name: &str,
    poll: Option<Duration>,
) -> EngineHandle {
    let tokens = Arc::new(Tokens(mock.token(mri).unwrap()));
    let origin = mock.origin();
    let http = || {
        HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)
            .unwrap()
            .with_middle_tier(MIDDLE_TIER_BASE)
            .unwrap()
    };
    engine::start(Parts {
        calls: None,
        store: Store::open(&dir.path().join(format!("{name}.sqlite"))).unwrap(),
        client: Arc::new(Client::new(http().with_csa(CSA_BASE).unwrap())),
        outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(mri), name)),
        push: None,
        options: EngineOptions {
            poll,
            ..EngineOptions::default()
        },
        known_names: Vec::new(),
    })
    .unwrap()
}

/// a's engine as the app starts an account: its session only for the sign-out watch, reaching nothing (an empty
/// in-memory store, a loopback port nothing listens on).
fn started(handle: EngineHandle) -> Started<MemorySecretStore> {
    started_as(handle, UPN, LAB_A, teams_mock::TENANT)
}

/// [`started`] for the account `upn`, `mri`, signed in to `tenant`.
fn started_as(handle: EngineHandle, upn: &str, mri: &str, tenant: &str) -> Started<MemorySecretStore> {
    let account = PersonalAccount::new(upn, mri.strip_prefix("8:orgid:").unwrap(), tenant).unwrap();
    let session = Session::new(
        upn,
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

#[test]
fn a_plain_launch_hands_off_activate_and_a_link_open_link() {
    assert_eq!(cli(&[]).hand_off(), Some(Request::Activate));
    let link = msteams_link();
    assert_eq!(
        cli(&[link.as_str()]).hand_off(),
        Some(Request::OpenLink { url: link.clone() })
    );
    assert_eq!(
        cli(&["--ctl-socket", "/run/elsewhere.sock"]).hand_off(),
        Some(Request::Activate)
    );
}

#[test]
fn forget_account_and_the_subcommands_are_not_handed_off() {
    assert_eq!(cli(&["--forget", "someone@example.test"]).hand_off(), None);
    assert_eq!(cli(&["--account", "someone@example.test"]).hand_off(), None);
    assert_eq!(cli(&["--lab", "a", "--secrets-fd", "3"]).hand_off(), None);
    // a subcommand's name is the subcommand, not a link
    let snapshot = cli(&["snapshot", "--to", "/nowhere"]);
    assert!(snapshot.command.is_some() && snapshot.url.is_none());
    assert_eq!(snapshot.hand_off(), None);
    assert!(Cli::try_parse_from(["ngteams", "--forget", "someone@example.test", "msteams:/l/x"]).is_err());
}

#[test]
fn the_lab_and_the_read_only_mode_take_no_link() {
    let link = msteams_link();
    let lab = cli(&["--lab", "a", "--secrets-fd", "3", link.as_str()]);
    assert!(lab.lab_mode().unwrap_err().contains("link"));
    let read_only = cli(&[
        "--read-only",
        "--account",
        "someone@example.test",
        "--data",
        "/nowhere",
        "--secrets-fd",
        "3",
        link.as_str(),
    ]);
    assert!(read_only.read_only_mode(None).unwrap_err().contains("link"));
}

#[test]
fn a_second_launch_hands_off_to_the_running_app_and_ends() {
    let running = Running::start(false);
    let request = cli(&["--ctl-socket", running.socket.to_str().unwrap()])
        .hand_off()
        .unwrap();
    assert_eq!(running.handed(request), HandOff::Done { note: None });
    let Ok(Response::Status(status)) = running.ask(Request::Status) else {
        panic!("status");
    };
    assert_eq!(status.window, WindowState::Shown);
}

#[test]
fn a_hung_app_times_out_and_the_second_launch_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ctl.sock");
    // takes connections (the kernel's backlog) and never answers
    let _hung = Listener::bind(&socket).unwrap();
    let timeouts = Timeouts {
        connect: Duration::from_secs(1),
        read: Duration::from_millis(200),
        write: Duration::from_secs(1),
    };
    let start = Instant::now();
    let HandOff::Failed(why) = handoff::hand_off(&socket, Request::Activate, timeouts) else {
        panic!("a hung app isn't handed off to");
    };
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    assert!(why.contains("didn't answer in time"), "{why}");
    assert!(why.contains(&socket.display().to_string()), "{why}");
}

#[test]
fn a_link_is_waited_for_past_the_short_answer_while_its_meeting_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("ctl.sock");
    let listener = Listener::bind(&socket).unwrap();
    // an app that greets at once and answers the link only after the short bound, as one reading a slow meeting
    let app = std::thread::spawn(move || {
        let stream = listener.accept().unwrap();
        let mut reader = LineReader::new(BufReader::new(stream.try_clone().unwrap()));
        let mut writer = stream;
        let mut answer = |id: u64, response| {
            let line = ResponseLine {
                id,
                outcome: Answered::Ok(response),
            };
            codec::write_line(&mut writer, &line).unwrap();
        };
        let hello: RequestLine = reader.read().unwrap().unwrap();
        answer(
            hello.id,
            Response::Hello(Hello {
                protocol: PROTOCOL_VERSION,
                app: "synthetic".to_owned(),
            }),
        );
        let asked: RequestLine = reader.read().unwrap().unwrap();
        std::thread::sleep(Duration::from_millis(800));
        answer(asked.id, Response::Done);
        asked.request
    });
    let timeouts = Timeouts {
        connect: Duration::from_secs(1),
        read: Duration::from_millis(200),
        write: Duration::from_secs(1),
    };
    let request = Request::OpenLink { url: msteams_link() };
    assert_eq!(
        handoff::hand_off(&socket, request.clone(), timeouts),
        HandOff::Done { note: None }
    );
    assert_eq!(app.join().unwrap(), request);
}

#[test]
fn nobody_behind_the_socket_is_a_normal_start_that_replaces_a_stale_file() {
    let dir = tempfile::tempdir().unwrap();
    let socket = socket_of(dir.path());
    assert_eq!(
        handoff::hand_off(&socket, Request::Activate, handoff::TIMEOUTS),
        HandOff::NotRunning
    );
    teams_ctl::prepare_dir(&socket).unwrap();
    drop(Listener::bind(&socket).unwrap());
    assert_eq!(socket.exists(), cfg!(unix), "only Unix sockets leave a stale file");
    assert_eq!(
        handoff::hand_off(&socket, Request::Activate, handoff::TIMEOUTS),
        HandOff::NotRunning
    );
    // the app started then binds over it
    let running = Running::start_in(dir, false);
    assert_eq!(running.handed(Request::Activate), HandOff::Done { note: None });
}

#[test]
fn an_error_answer_fails_the_hand_off_with_its_message() {
    // an app without calls joins no meeting
    let running = Running::start(false);
    let HandOff::Failed(why) = running.handed(Request::OpenLink { url: msteams_link() }) else {
        panic!("a link the app can't open isn't done");
    };
    assert!(
        why.starts_with("the running Teams: ") && why.contains("no calls"),
        "{why}"
    );
}

#[test]
fn a_meetup_join_link_in_either_form_opens_its_pre_join() {
    for link in [msteams_link(), https_link()] {
        let running = Running::start(true);
        let request = Request::OpenLink { url: link.clone() };
        assert_eq!(running.handed(request), HandOff::Done { note: None }, "{link}");
        let prejoin = running.prejoin().unwrap_or_else(|| panic!("{link}: no pre-join"));
        assert_eq!(prejoin.to_join.chat(), Some(THREAD));
        assert_eq!(prejoin.to_join.meeting().unwrap().organizer_id, ORGANIZER);
        assert_eq!(prejoin.to_join.meeting().unwrap().tenant_id, TENANT);
        // the mock has no such thread: the link's organizer, under the pre-join's own title
        assert_eq!(prejoin.to_join.title(), "Meeting");
        assert!(!prejoin.joining, "nothing is joined");
    }
}

#[test]
fn a_link_naming_no_organizer_whose_chat_names_no_meeting_opens_nothing() {
    let running = Running::start(true);
    let answered = running.ask(Request::OpenLink {
        url: format!("msteams:{PATH}"),
    });
    let Err(ClientError::Server(error)) = answered else {
        panic!("{answered:?}");
    };
    assert!(
        matches!(error.code, ErrorCode::Engine | ErrorCode::NoMeeting),
        "{error:?}"
    );
    assert!(running.prejoin().is_none());
}

#[test]
fn an_unknown_link_shows_the_window_and_says_so() {
    let running = Running::start(true);
    for url in [
        "https://example.test/l/meetup-join/19%3ameeting_SyntheticHandoff%40thread.v2/0",
        "msteams:/l/chat/0/0?users=someone@example.test",
        "not a link",
    ] {
        let HandOff::Done { note: Some(note) } = running.handed(Request::OpenLink { url: url.to_owned() }) else {
            panic!("{url}: not shown");
        };
        assert!(note.contains("window is shown"), "{note}");
    }
    assert!(running.prejoin().is_none());
}

#[test]
fn the_link_the_app_started_with_opens_once_it_runs() {
    let running = Running::start(true);
    running.cx.update(|cx| app::open_link(https_link(), cx));
    pump_until(&running.cx, Duration::from_millis(10), |cx| {
        calls(cx).read(cx).prejoin().is_some()
    });
    assert_eq!(running.prejoin().unwrap().to_join.chat(), Some(THREAD));
}

#[test]
fn links_are_read_by_their_shape() {
    let meeting = Some(MeetingInfo {
        organizer_id: ORGANIZER.to_owned(),
        tenant_id: TENANT.to_owned(),
    });
    let of = |chat: &str, meeting: Option<MeetingInfo>| Link::Meeting {
        chat: chat.to_owned(),
        meeting,
    };
    assert_eq!(Link::of(&msteams_link()), of(THREAD, meeting.clone()));
    assert_eq!(Link::of(&https_link()), of(THREAD, meeting.clone()));
    assert_eq!(Link::of(&format!(" MSTEAMS:{PATH}{CONTEXT}\n")), of(THREAD, meeting));
    assert_eq!(Link::of(&format!("msteams:{PATH}")), of(THREAD, None));
    for other in [
        format!("https://elsewhere.example.test{PATH}{CONTEXT}"),
        format!("http://teams.microsoft.com{PATH}{CONTEXT}"),
        "msteams:/l/meetup-join/not-a-thread/0".to_owned(),
        "https://teams.microsoft.com/l/chat/0/0".to_owned(),
        "msteams".to_owned(),
        String::new(),
    ] {
        assert_eq!(Link::of(&other), Link::Other, "{other}");
    }
}

/// The links Copy link gives for the mock's chats, its team channel, a post and a reply there (as in
/// `tests/fixtures/links/copy-links.json`).
fn chat_link(chat: &str) -> String {
    let id = encoded(chat);
    format!("https://teams.cloud.microsoft/l/chat/{id}/conversations?context=%7B%22contextType%22%3A%22chat%22%7D")
}

fn channel_link(tenant: &str) -> String {
    let id = encoded(TEAM_CHANNEL);
    format!(
        "https://teams.cloud.microsoft/l/channel/{id}/Made%20up?groupId=00000000-0000-4000-8000-0000000000e1&tenantId={tenant}"
    )
}

/// A thread's id as a link's segment: its `:` and `@` percent-encoded, as Copy link writes it.
fn encoded(id: &str) -> String {
    id.replace(':', "%3A").replace('@', "%40")
}

fn message_link(conversation: &str, message: &str, post: Option<&str>) -> String {
    match post {
        Some(post) => format!(
            "https://teams.cloud.microsoft/l/message/{conversation}/{message}?tenantId={}&parentMessageId={post}&createdTime={message}",
            teams_mock::TENANT
        ),
        None => format!("msteams:/l/message/{conversation}/{message}?context=%7B%22contextType%22%3A%22chat%22%7D"),
    }
}

/// The channel's post whose replies the mock holds, and a reply in it (`channel-messages.json`).
const POST: &str = "1760000300000";
const REPLY: &str = "1760000300200";

impl Running {
    /// `url` handed off once, after the shown account's chats are synced (this engine has no push channel to sync
    /// them).
    fn opened(&self, url: &str) -> HandOff {
        assert!(matches!(self.ask(Request::Sync), Ok(Response::Synced(_))));
        self.handed(Request::OpenLink { url: url.to_owned() })
    }

    fn ui(&self) -> teams_ctl::protocol::UiState {
        let Ok(Response::UiState(ui)) = self.ask(Request::UiState) else {
            panic!("ui state");
        };
        ui
    }
}

#[test]
fn a_chat_link_opens_its_chat_and_a_message_link_its_message() {
    let running = Running::start(false);
    assert_eq!(running.opened(&chat_link(ABC_CHAT)), HandOff::Done { note: None });
    let ui = running.ui();
    assert_eq!((ui.view, ui.chat.as_deref()), (View::Chat, Some(ABC_CHAT)));
    let posted = running
        .mock
        .post_as(LAB_B, AB_CHAT, "<p>Made-up linked line</p>")
        .unwrap();
    let link = message_link(AB_CHAT, &posted, None);
    assert_eq!(running.opened(&link), HandOff::Done { note: None });
    let ui = running.ui();
    assert_eq!((ui.view, ui.chat.as_deref()), (View::Chat, Some(AB_CHAT)));
}

#[test]
fn a_channel_link_opens_its_channel_and_a_post_or_reply_link_its_thread() {
    let running = Running::start(false);
    assert_eq!(
        running.opened(&channel_link(teams_mock::TENANT)),
        HandOff::Done { note: None }
    );
    let ui = running.ui();
    assert_eq!((ui.view, ui.chat.as_deref()), (View::Channel, Some(TEAM_CHANNEL)));
    running.handed(Request::OpenLink {
        url: chat_link(ABC_CHAT),
    });
    for link in [
        message_link(TEAM_CHANNEL, POST, Some(POST)),
        message_link(TEAM_CHANNEL, REPLY, Some(POST)),
    ] {
        assert_eq!(running.opened(&link), HandOff::Done { note: None }, "{link}");
        let ui = running.ui();
        assert_eq!(
            (ui.view, ui.chat.as_deref()),
            (View::Channel, Some(TEAM_CHANNEL)),
            "{link}"
        );
    }
}

#[test]
fn a_link_to_what_no_account_sees_says_so_as_teams_does() {
    let mut running = Running::start(false);
    // the first sync is in once a chat of a's opens
    assert_eq!(running.opened(&chat_link(AB_CHAT)), HandOff::Done { note: None });
    for (link, words, channel) in [
        (
            chat_link("19:5ynthet1cn0tamember000000000000@thread.v2"),
            "in a chat you're not in",
            false,
        ),
        (
            message_link("19:5ynthet1cn0tamember000000000000@thread.v2", "1760000000100", None),
            "in a chat you're not in",
            false,
        ),
        (
            message_link(
                "19:Synthetic_NotAMember-000000000000000001@thread.tacv2",
                POST,
                Some(POST),
            ),
            "in a team you're not in",
            true,
        ),
        (
            format!(
                "https://teams.cloud.microsoft/l/channel/{}/Made%20up",
                encoded("19:Synthetic_NotAMember-000000000000000001@thread.tacv2")
            ),
            "in a team you're not in",
            true,
        ),
    ] {
        let started = running.cx.executor().now();
        let HandOff::Failed(why) = running.handed(Request::OpenLink { url: link.clone() }) else {
            panic!("{link}: opened");
        };
        let waited = running.cx.executor().now() - started;
        // a channel is looked for once, also while the first catch-up hasn't come
        assert!(!channel || waited < Duration::from_secs(5), "{link}: {waited:?}");
        assert!(
            why.starts_with("the running Teams: We can't take you") && why.contains(words),
            "{why}"
        );
        let shown = running.cx.read(|cx| notice(&running.desktop, cx));
        assert!(shown.as_deref().is_some_and(|shown| shown.contains(words)), "{shown:?}");
        // Enter is the dialog's OK
        let window = running.cx.read(|cx| running.desktop.read(cx).window()).unwrap();
        running.cx.simulate_keystrokes(window.into(), "enter");
        running.cx.run_until_parked();
        assert_eq!(running.cx.read(|cx| notice(&running.desktop, cx)), None, "{link}");
    }
    let ui = running.ui();
    assert_eq!(ui.chat.as_deref(), Some(AB_CHAT), "what was shown stays");
}

#[test]
fn a_chat_link_is_looked_for_again_while_no_catch_up_has_come() {
    let running = Running::start(false);
    let socket = running.socket.clone();
    let url = chat_link(AC_CHAT);
    // the chats come in only while the link is looked for again
    let (handed, synced) = pumped_advancing(&running.cx, Duration::from_millis(10), move || {
        let sync = std::thread::spawn({
            let socket = socket.clone();
            move || {
                std::thread::sleep(Duration::from_millis(300));
                ctl_support::connect(&socket)?.request(None, Request::Sync)
            }
        });
        let handed = handoff::hand_off(&socket, Request::OpenLink { url }, handoff::TIMEOUTS);
        (handed, sync.join().unwrap())
    });
    assert!(matches!(synced, Ok(Response::Synced(_))), "{synced:?}");
    assert_eq!(handed, HandOff::Done { note: None });
    let ui = running.ui();
    assert_eq!((ui.view, ui.chat.as_deref()), (View::Chat, Some(AC_CHAT)));
}

#[test]
fn after_the_first_catch_up_a_chat_link_is_looked_for_once() {
    let running = Running::start_polled();
    pump_until(&running.cx, Duration::from_millis(10), |cx| {
        app::bridges(cx)[0].read(cx).models().status.read(cx).catch_ups > 0
    });
    assert_eq!(
        running.handed(Request::OpenLink {
            url: chat_link(AB_CHAT)
        }),
        HandOff::Done { note: None }
    );
    let started = running.cx.executor().now();
    let HandOff::Failed(why) = running.handed(Request::OpenLink {
        url: chat_link("19:5ynthet1cn0tamember000000000000@thread.v2"),
    }) else {
        panic!("opened a chat a isn't in");
    };
    assert!(why.contains("in a chat you're not in"), "{why}");
    let waited = running.cx.executor().now() - started;
    // half the look-again wait: the clock goes on also while the hand-off is pumped
    assert!(
        waited < Duration::from_secs(5),
        "{waited:?}: looked for again after the catch-up"
    );
}

#[test]
fn a_link_for_an_account_whose_engine_stopped_says_so() {
    let running = Running::start(false);
    running.cx.update(|cx| {
        app::bridges(cx)[0].update(cx, teams_ui::Bridge::shutdown).detach();
    });
    running.cx.run_until_parked();
    let HandOff::Failed(why) = running.handed(Request::OpenLink {
        url: chat_link(AB_CHAT),
    }) else {
        panic!("opened in a stopped account");
    };
    assert!(why.contains("engine stopped"), "{why}");
    let shown = running.cx.read(|cx| notice(&running.desktop, cx));
    assert!(
        shown.as_deref().is_some_and(|shown| shown.contains("engine stopped")),
        "{shown:?}"
    );
}

/// What the window's link notice says, while one shows.
fn notice(desktop: &Entity<teams_ui::Desktop>, cx: &gpui::App) -> Option<String> {
    let window = desktop.read(cx).window()?;
    let shell = window
        .read(cx)
        .ok()?
        .view()
        .clone()
        .downcast::<teams_ui::view::Root>()
        .ok()?
        .read(cx)
        .shell_in(cx)?
        .clone();
    let dialog = shell.read(cx).team_dialog()?.clone();
    let notice = dialog.downcast::<teams_ui::link_notice::LinkNotice>().ok()?;
    Some(notice.read(cx).words().to_string())
}

#[test]
fn a_link_of_another_organization_names_none_of_the_accounts() {
    let running = Running::start(false);
    let other = "00000000-0000-4000-8000-0000000000f9";
    let HandOff::Failed(why) = running.handed(Request::OpenLink {
        url: channel_link(other),
    }) else {
        panic!("opened in an account of another tenant");
    };
    assert!(why.contains(teams_ui::link_notice::NOT_SIGNED_IN), "{why}");
    let shown = running.cx.read(|cx| notice(&running.desktop, cx));
    assert!(
        shown
            .as_deref()
            .is_some_and(|shown| shown.contains(teams_ui::link_notice::NOT_SIGNED_IN)),
        "{shown:?}"
    );
    // --account names the account whatever the link's tenant
    let answered = running.ask_as(
        UPN,
        Request::OpenLink {
            url: channel_link(other),
        },
    );
    assert!(
        !matches!(answered, Err(ClientError::Server(ref error)) if error.code == ErrorCode::UnknownAccount),
        "{answered:?}"
    );
}

#[test]
fn a_link_opens_in_the_shown_account_that_sees_it_else_in_the_next_one() {
    let running = Running::start_with_b(teams_mock::TENANT);
    for account in [UPN, UPN_B] {
        assert!(matches!(
            running.ask_as(account, Request::Sync),
            Ok(Response::Synced(_))
        ));
    }
    assert!(running.ask(Request::SwitchAccount { to: UPN_B.to_owned() }).is_ok());
    // a and b both have the a↔b chat: b, shown, opens it
    assert_eq!(running.opened(&chat_link(AB_CHAT)), HandOff::Done { note: None });
    let ui = running.ui();
    assert_eq!((ui.shown.as_deref(), ui.chat.as_deref()), (Some(UPN_B), Some(AB_CHAT)));
    // only a has the a↔c chat
    assert_eq!(running.opened(&chat_link(AC_CHAT)), HandOff::Done { note: None });
    let ui = running.ui();
    assert_eq!((ui.shown.as_deref(), ui.chat.as_deref()), (Some(UPN), Some(AC_CHAT)));
}

#[test]
fn a_link_naming_a_tenant_opens_only_in_that_tenants_accounts() {
    let other = "00000000-0000-4000-8000-0000000000f9";
    let running = Running::start_with_b(other);
    for account in [UPN, UPN_B] {
        assert!(matches!(
            running.ask_as(account, Request::Sync),
            Ok(Response::Synced(_))
        ));
    }
    let of = |tenant: &str| {
        format!(
            "https://teams.microsoft.com/l/chat/{}/0?tenantId={tenant}",
            encoded(AC_CHAT)
        )
    };
    // a has the a↔c chat, but the link is of b's tenant, and b isn't in it
    let HandOff::Failed(why) = running.handed(Request::OpenLink { url: of(other) }) else {
        panic!("opened in an account of another tenant");
    };
    assert!(why.contains("in a chat you're not in"), "{why}");
    assert_eq!(running.ui().shown.as_deref(), Some(UPN_B));
    assert_eq!(
        running.handed(Request::OpenLink {
            url: of(teams_mock::TENANT)
        }),
        HandOff::Done { note: None }
    );
    let ui = running.ui();
    assert_eq!((ui.shown.as_deref(), ui.chat.as_deref()), (Some(UPN), Some(AC_CHAT)));
}

#[test]
fn a_chat_or_channel_link_opens_behind_a_meeting_pre_join_and_leaves_it_alone() {
    let running = Running::start(true);
    assert!(matches!(running.ask(Request::Sync), Ok(Response::Synced(_))));
    assert_eq!(
        running.handed(Request::OpenLink { url: msteams_link() }),
        HandOff::Done { note: None }
    );
    let before = running.prejoin().expect("the meeting's pre-join");
    for (link, view, opened) in [
        (format!("msteams:/l/chat/{}/0", encoded(AB_CHAT)), View::Chat, AB_CHAT),
        (
            format!(
                "msteams://teams.microsoft.com/l/channel/{}/Made%20up",
                encoded(TEAM_CHANNEL)
            ),
            View::Channel,
            TEAM_CHANNEL,
        ),
    ] {
        assert_eq!(
            running.handed(Request::OpenLink { url: link.clone() }),
            HandOff::Done { note: None },
            "{link}"
        );
        let ui = running.ui();
        assert_eq!((ui.view, ui.chat.as_deref()), (view, Some(opened)), "{link}");
        let after = running
            .prejoin()
            .unwrap_or_else(|| panic!("{link}: the pre-join closed"));
        assert_eq!(after.to_join.chat(), before.to_join.chat(), "{link}");
        assert!(!after.joining, "{link}: nothing is joined");
    }
}

#[test]
fn two_links_handed_at_once_both_answer_and_one_of_them_shows() {
    let running = Running::start(false);
    assert!(matches!(running.ask(Request::Sync), Ok(Response::Synced(_))));
    let socket = running.socket.clone();
    let (first, second) = pumped_advancing(&running.cx, Duration::from_millis(10), move || {
        let other = std::thread::spawn({
            let socket = socket.clone();
            move || {
                handoff::hand_off(
                    &socket,
                    Request::OpenLink {
                        url: chat_link(AC_CHAT),
                    },
                    handoff::TIMEOUTS,
                )
            }
        });
        let first = handoff::hand_off(
            &socket,
            Request::OpenLink {
                url: channel_link(teams_mock::TENANT),
            },
            handoff::TIMEOUTS,
        );
        (first, other.join().unwrap())
    });
    assert_eq!(first, HandOff::Done { note: None });
    assert_eq!(second, HandOff::Done { note: None });
    let ui = running.ui();
    assert!(
        matches!(
            (ui.view, ui.chat.as_deref()),
            (View::Channel, Some(TEAM_CHANNEL)) | (View::Chat, Some(AC_CHAT))
        ),
        "{ui:?}"
    );
}

#[test]
fn the_desktop_entry_hands_links_over_and_the_installer_keeps_that() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let entry = std::fs::read_to_string(root.join("packaging/com.nickalie.ngteams.desktop")).unwrap();
    let lines: Vec<&str> = entry.lines().collect();
    assert!(lines.contains(&"Exec=ngteams %u"), "{entry}");
    assert!(lines.contains(&"MimeType=x-scheme-handler/msteams;"), "{entry}");
    let installer = std::fs::read_to_string(root.join("scripts/install.sh")).unwrap();
    assert!(
        installer.contains(r#"sed "s|^Exec=ngteams %u$|Exec=$lib/ngteams %u|""#),
        "the installer's Exec rewrite matches the entry's line"
    );
}
