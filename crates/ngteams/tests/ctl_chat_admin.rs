//! The control socket's chat admin writes (`ctl::chat_admin`) and `new_chat` with a topic, through the real protocol
//! and server, over lab account a's engine on the mock chat service (`teams-mock`, loopback only). Each write goes out
//! through a's outbox, and a later read shows what it changed: the chat's name, its members, its unread count, the
//! activity item's read state. The errors have their own codes, and the read-only app refuses each write and sends
//! nothing. Every name, address and id is made up or the mock's own.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

#[expect(dead_code, reason = "the shared harness holds more than this test uses")]
mod ctl_support;

use std::future::{self, Future};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ctl_support::{ask, quit};
use gpui::TestAppContext;
use ngteams::accounts::{Runner, Started};
use ngteams::accounts_file::{PersonalAccount, PersonalPaths};
use ngteams::app::{self, Launch};
use ngteams::setup::Setup;
use serde_json::{Value, json};
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient, TokenError};
use teams_core::account::AccountEngine;
use teams_core::engine::{self, EngineOptions, Parts};
use teams_core::{CallFloor, EngineRequests, Outbox};
use teams_ctl::ClientError;
use teams_ctl::protocol::{
    ActivityRow, ChatRow, CtlError, ErrorCode, OutboxRow, OutboxState, Request, Response, SharedHistory,
};
use teams_mock::{AB_CHAT, CHANNEL, CHAT_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, TENANT};
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_ui::bus::BusError;
use teams_ui::{SettingsFile, ViewTrace};
use wiremock::matchers::{method, path};
use wiremock::{Mock, Request as Asked, ResponseTemplate};

const UPN: &str = "bot-a@lab.example.test";
const C_MAIL: &str = "cee@lab.example.test";
const MEETING_CHAT: &str = "19:meeting_madeupadmin@thread.v2";

/// a's token, as its session would give it.
struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

/// The people search's answer: c, and b, for a query their name or mail holds.
fn directory_answer(request: &Asked) -> ResponseTemplate {
    let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
    let query = body["EntityRequests"][0]["query"]["queryString"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let results: Vec<Value> = [
        (LAB_B, "Bee Example", "bee@lab.example.test"),
        (LAB_C, "Cee Example", C_MAIL),
    ]
    .iter()
    .filter(|(_, name, mail)| name.to_lowercase().contains(&query) || mail.contains(&query))
    .map(|(mri, name, mail)| {
        json!({ "Type": "People", "Source": {
            "DisplayName": name, "MRI": mri, "UserPrincipalName": mail, "EmailAddresses": [mail],
        }})
    })
    .collect();
    let answer = json!({ "EntitySets": [{ "ResultSets": [{ "Results": results, "MoreResultsAvailable": false }] }] });
    ResponseTemplate::new(200).set_body_raw(answer.to_string(), "application/json")
}

/// The mock, and the app of lab account a on it serving its control socket.
struct Lab {
    mock: ChatServiceMock,
    requests: EngineRequests,
    /// The group chat of a and b, "Lab plans".
    group: String,
    socket: PathBuf,
    cx: TestAppContext,
    _dir: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
}

impl Lab {
    fn start(read_only: bool) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = runtime.block_on(async {
            let mock = ChatServiceMock::start().await.unwrap();
            mock.mount(
                Mock::given(method("POST"))
                    .and(path("/searchservice/api/v2/query"))
                    .respond_with(directory_answer)
                    .with_priority(1),
            )
            .await;
            mock
        });
        let group = mock.add_group("Lab plans", &[LAB_A, LAB_B]).unwrap();
        assert!(mock.add_meeting_chat(MEETING_CHAT, "Made-up sync", &[LAB_A, LAB_B]));
        let dir = tempfile::tempdir().unwrap();
        let handle = {
            let _entered = runtime.enter();
            let http = || {
                let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
                let http = HttpTransport::with_mock_origin(tokens, CHAT_BASE, &mock.origin()).unwrap();
                if read_only { http.read_only() } else { http }
            };
            engine::start(Parts {
                calls: None,
                store: Store::open(&dir.path().join("a.sqlite")).unwrap(),
                client: Arc::new(Client::new(http())),
                outbox: Outbox::new(Arc::new(http()), Author::new(Mri::new(LAB_A), "bot-a")),
                push: None,
                options: EngineOptions::default(),
                known_names: Vec::new(),
            })
            .unwrap()
        };
        let requests = handle.requests();
        requests.sync().blocking_wait().unwrap();
        let socket = dir.path().join("run/ngteams/ctl.sock");
        let cx = TestAppContext::single();
        let launch = Launch {
            first: started(handle),
            others: Vec::new(),
            settings: {
                let settings = app::settings(SettingsFile::new(dir.path().join("settings.toml")), None);
                if read_only { settings.read_only() } else { settings }
            },
            bus: Err(BusError::NotGiven),
            sign_in_again: Rc::new(|_| Rc::new(|_| {})),
            runner: Runner {
                setup: Setup::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data"))).unwrap(),
                floor: CallFloor::new(),
                devices: None,
            },
            read_only,
            trace: Arc::new(ViewTrace::off()),
            ctl: Some(socket.clone()),
        };
        assert!(cx.update(|cx| app::launch(cx, launch)).is_ok(), "the window opens");
        cx.run_until_parked();
        Self {
            mock,
            requests,
            group,
            socket,
            cx,
            _dir: dir,
            runtime,
        }
    }

    fn ask(&self, request: Request) -> Result<Response, ClientError> {
        ask(&self.cx, &self.socket, None, request)
    }

    /// The row `request` answers with, sent.
    fn sent(&self, request: Request, write: &str) -> OutboxRow {
        let asked = format!("{request:?}");
        match self.ask(request) {
            Ok(Response::Outbox(row)) => {
                assert_eq!(
                    (row.write.as_str(), row.state),
                    (write, OutboxState::Sent),
                    "{asked}: {row:?}"
                );
                row
            }
            other => panic!("{asked}: {other:?}"),
        }
    }

    /// The error `request` answers with.
    fn refused(&self, request: Request) -> CtlError {
        let asked = format!("{request:?}");
        match self.ask(request) {
            Err(ClientError::Server(error)) => error,
            other => panic!("{asked}: {other:?}"),
        }
    }

    fn chat(&self, id: &str) -> ChatRow {
        let Ok(Response::Chats { chats }) = self.ask(Request::Chats {
            unread_only: false,
            limit: None,
        }) else {
            panic!("the chats are read");
        };
        chats
            .into_iter()
            .find(|chat| chat.id == id)
            .unwrap_or_else(|| panic!("{id} is listed"))
    }

    fn members(&self, chat: &str) -> Vec<String> {
        let Ok(Response::Members { members }) = self.ask(Request::Members { chat: chat.to_owned() }) else {
            panic!("the members are read");
        };
        let mut mris: Vec<String> = members.into_iter().map(|member| member.mri).collect();
        mris.sort();
        mris
    }

    fn activity(&self) -> Vec<ActivityRow> {
        let Ok(Response::Activity { items }) = self.ask(Request::Activity {
            filter: None,
            search: None,
            limit: None,
            since: None,
            until: None,
        }) else {
            panic!("the feed is read");
        };
        items
    }

    fn read_of(&self, id: &str) -> bool {
        self.activity()
            .into_iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("{id} is in the feed"))
            .read
    }

    /// The writes the mock received: every request but a read.
    fn not_reads(&self) -> Vec<String> {
        self.runtime
            .block_on(self.mock.received_requests())
            .iter()
            .filter(|request| request.method.as_str() != "GET" && !request.url.path().contains("searchservice"))
            .map(|request| format!("{} {}", request.method, request.url.path()))
            .collect()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        quit(&self.cx);
    }
}

/// a's engine as the app starts an account: its session only for the sign-out watch, reaching nothing.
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

fn rename(chat: &str, name: &str) -> Request {
    Request::RenameChat {
        chat: chat.to_owned(),
        name: name.to_owned(),
        wait: true,
    }
}

fn add(chat: &str, people: &[&str]) -> Request {
    Request::AddPeople {
        chat: chat.to_owned(),
        people: people.iter().map(|&person| person.to_owned()).collect(),
        history: SharedHistory::All,
        wait: true,
    }
}

/// A made-up mention of a by b in a–b, as the feed carries it.
fn mention(message: u64, preview: &str) -> Value {
    json!({
        "activityType": "mentionInChat", "activitySubtype": "person", "activityId": 300_000 + message,
        "sourceThreadId": AB_CHAT, "sourceMessageId": message, "sourceUserId": LAB_B,
        "sourceUserImDisplayName": "Lab B", "messagePreview": preview, "sourceThreadType": "chat",
    })
}

#[test]
fn rename_names_a_group_chat_and_an_empty_name_takes_it_off() {
    let lab = Lab::start(false);
    let row = lab.sent(rename(&lab.group, "  Lab roadmap "), "rename_chat");
    assert_eq!(row.chat.as_deref(), Some(lab.group.as_str()), "{row:?}");
    assert_eq!(lab.chat(&lab.group).title, "Lab roadmap");

    // by its title, as the chat list names it
    lab.sent(rename("lab roadmap", "Lab plans two"), "rename_chat");
    assert_eq!(lab.chat(&lab.group).title, "Lab plans two");

    lab.sent(rename(&lab.group, ""), "rename_chat");
    assert_ne!(
        lab.chat(&lab.group).title,
        "Lab plans two",
        "the chat is called by its people again"
    );
}

#[test]
fn add_people_adds_them_by_mri_email_and_name_and_members_shows_them() {
    let lab = Lab::start(false);
    assert_eq!(lab.members(&lab.group), {
        let mut mris = vec![LAB_A.to_owned(), LAB_B.to_owned()];
        mris.sort();
        mris
    });
    for who in [C_MAIL, "cee example", LAB_C] {
        let error = lab.refused(add(&lab.group, &[LAB_B, who]));
        assert_eq!(error.code, ErrorCode::BadRequest, "b is in the chat already: {error:?}");
    }
    lab.sent(add(&lab.group, &["Cee Example"]), "add_members");
    let mut all = vec![LAB_A.to_owned(), LAB_B.to_owned(), LAB_C.to_owned()];
    all.sort();
    assert_eq!(lab.members(&lab.group), all);

    let again = lab.refused(add(&lab.group, &[C_MAIL]));
    assert_eq!(again.code, ErrorCode::BadRequest, "{again:?}");
    let me = lab.refused(add(&lab.group, &[LAB_A]));
    assert_eq!(me.code, ErrorCode::BadRequest, "{me:?}");
}

#[test]
fn a_chat_that_is_not_a_group_chat_or_not_there_and_a_person_not_found_are_refused_with_their_codes() {
    let lab = Lab::start(false);
    let before = lab.not_reads();
    for chat in [AB_CHAT, MEETING_CHAT, CHANNEL] {
        assert_eq!(
            lab.refused(rename(chat, "Name")).code,
            ErrorCode::NotAGroupChat,
            "{chat}"
        );
        assert_eq!(
            lab.refused(add(chat, &[LAB_C])).code,
            ErrorCode::NotAGroupChat,
            "{chat}"
        );
    }
    let channel = lab.refused(Request::MarkUnread {
        chat: CHANNEL.to_owned(),
        from: None,
        wait: false,
    });
    assert_eq!(channel.code, ErrorCode::BadRequest, "{channel:?}");
    for request in [rename("No such chat", "Name"), add("No such chat", &[LAB_C])] {
        assert_eq!(lab.refused(request).code, ErrorCode::UnknownChat);
    }
    let nobody = lab.refused(add(&lab.group, &["nobody@lab.example.test"]));
    assert_eq!(nobody.code, ErrorCode::UnknownPerson, "{nobody:?}");
    let ambiguous = lab.refused(add(&lab.group, &["example"]));
    assert_eq!(ambiguous.code, ErrorCode::AmbiguousPerson, "{ambiguous:?}");
    // one person found for a part of a name is still not named
    let part = lab.refused(add(&lab.group, &["Cee"]));
    assert_eq!(
        (part.code, part.candidates.len()),
        (ErrorCode::AmbiguousPerson, 1),
        "{part:?}"
    );
    let named_one = lab.refused(Request::NewChat {
        people: vec![LAB_B.to_owned()],
        topic: Some("Name".to_owned()),
        wait: false,
    });
    assert_eq!(named_one.code, ErrorCode::BadRequest, "{named_one:?}");
    let empty = lab.refused(add(&lab.group, &[" "]));
    assert_eq!(empty.code, ErrorCode::BadRequest, "{empty:?}");
    let unread = lab.refused(Request::MarkUnread {
        chat: AB_CHAT.to_owned(),
        from: Some("1".to_owned()),
        wait: false,
    });
    assert_eq!(unread.code, ErrorCode::BadRequest, "no message 1: {unread:?}");
    let unknown = lab.refused(Request::ActivityRead {
        item: "1".to_owned(),
        unread: false,
        wait: false,
    });
    assert_eq!(unknown.code, ErrorCode::UnknownActivity, "{unknown:?}");
    assert_eq!(lab.not_reads(), before, "nothing went out");
}

#[test]
fn mark_unread_marks_a_read_chat_unread_and_a_chat_unread_already_is_done() {
    let lab = Lab::start(false);
    let chat = lab.group.clone();
    let message = lab.mock.post_as(LAB_B, &chat, "<p>from b</p>").unwrap();
    lab.requests.sync_conversation(chat.clone()).blocking_wait().unwrap();
    let unread = |wait| Request::MarkUnread {
        chat: chat.clone(),
        from: None,
        wait,
    };
    assert!(lab.chat(&chat).unread > 0);
    assert_eq!(lab.ask(unread(false)).unwrap(), Response::Done, "unread already");

    lab.sent(
        Request::MarkRead {
            chat: chat.clone(),
            wait: true,
        },
        "read_receipt",
    );
    assert_eq!(lab.chat(&chat).unread, 0);
    lab.sent(
        Request::MarkUnread {
            chat: chat.clone(),
            from: Some(message),
            wait: true,
        },
        "unread_mark",
    );
    assert!(lab.chat(&chat).unread > 0, "unread from b's message on");

    // read again, then the chat list's mark from the newest message
    lab.sent(
        Request::MarkRead {
            chat: chat.clone(),
            wait: true,
        },
        "unread_mark",
    );
    assert_eq!(lab.chat(&chat).unread, 0, "read again");
    lab.sent(unread(true), "unread_mark");
    assert!(lab.chat(&chat).unread > 0, "the chat is unread again");

    // a newer message under the mark: one read ends the mark too
    lab.mock.post_as(LAB_B, &chat, "<p>newer from b</p>").unwrap();
    lab.requests.sync_conversation(chat.clone()).blocking_wait().unwrap();
    let before = lab.not_reads().len();
    lab.sent(
        Request::MarkRead {
            chat: chat.clone(),
            wait: true,
        },
        "unread_mark",
    );
    assert_eq!(lab.chat(&chat).unread, 0, "read, the mark ended");
    assert_eq!(lab.not_reads()[before..].len(), 2, "the receipt and the mark's end");

    // a refused receipt under the mark: the answer is the receipt's row, not the mark's end
    lab.sent(unread(true), "unread_mark");
    lab.mock.post_as(LAB_B, &chat, "<p>newest from b</p>").unwrap();
    lab.requests.sync_conversation(chat.clone()).blocking_wait().unwrap();
    lab.runtime.block_on(
        lab.mock.mount(
            wiremock::Mock::given(wiremock::matchers::method("PUT"))
                .and(wiremock::matchers::query_param("name", "consumptionhorizon"))
                .respond_with(wiremock::ResponseTemplate::new(403))
                .up_to_n_times(1)
                .with_priority(1),
        ),
    );
    let refused = lab.ask(Request::MarkRead { chat, wait: true });
    assert!(
        matches!(&refused, Ok(Response::Outbox(row)) if row.write == "read_receipt" && row.state != OutboxState::Sent),
        "{refused:?}"
    );
}

#[test]
fn activity_read_and_unread_mark_one_item_and_all_read_marks_each() {
    let lab = Lab::start(false);
    let first = lab
        .mock
        .add_activity(LAB_A, &mention(11, "Made-up first"), false)
        .unwrap();
    let second = lab
        .mock
        .add_activity(LAB_A, &mention(12, "Made-up second"), false)
        .unwrap();
    lab.requests.sync().blocking_wait().unwrap();
    assert!(!lab.read_of(&first) && !lab.read_of(&second));

    let item = |id: &str, unread| Request::ActivityRead {
        item: id.to_owned(),
        unread,
        wait: true,
    };
    lab.sent(item(&first, false), "activity_read");
    assert!(lab.read_of(&first), "marked read");
    assert!(!lab.read_of(&second), "the other item stays unread");
    lab.sent(item(&first, true), "activity_read");
    assert!(!lab.read_of(&first), "marked unread again");

    lab.sent(Request::ActivityAllRead { wait: true }, "feed_read");
    assert!(lab.activity().iter().all(|item| item.read), "{:?}", lab.activity());
}

#[test]
fn new_chat_with_a_topic_makes_a_group_chat_of_that_name() {
    let lab = Lab::start(false);
    let row = lab.sent(
        Request::NewChat {
            people: vec![LAB_B.to_owned(), LAB_C.to_owned()],
            topic: Some(" Lab launch ".to_owned()),
            wait: true,
        },
        "create_chat",
    );
    let made = row.chat.expect("the chat made");
    lab.requests.sync().blocking_wait().unwrap();
    let chat = lab.chat(&made);
    assert_eq!(
        (chat.title.as_str(), chat.chat_type.as_str()),
        ("Lab launch", "group"),
        "{chat:?}"
    );
}

#[test]
fn the_read_only_app_refuses_each_chat_admin_write_and_sends_nothing() {
    let lab = Lab::start(true);
    let group = lab.group.clone();
    for write in [
        rename(&group, "Name"),
        add(&group, &[LAB_C]),
        Request::MarkUnread {
            chat: AB_CHAT.to_owned(),
            from: None,
            wait: false,
        },
        Request::ActivityRead {
            item: "1".to_owned(),
            unread: true,
            wait: false,
        },
        Request::ActivityAllRead { wait: false },
        Request::NewChat {
            people: vec![LAB_B.to_owned(), LAB_C.to_owned()],
            topic: Some("Name".to_owned()),
            wait: false,
        },
    ] {
        assert_eq!(lab.refused(write).code, ErrorCode::RefusedReadOnly);
    }
    assert_eq!(lab.not_reads(), Vec::<String>::new());
}
