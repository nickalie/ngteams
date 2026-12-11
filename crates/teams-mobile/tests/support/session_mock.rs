//! The event pull over real engines against the mock chat service and its Trouter (`teams-mock`), with made-up
//! tokens; and the change that each engine event makes.

use std::future::{self, Future};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use teams_auth::secrets::Secret;
use teams_auth::session::{AccessToken, Renewal, SignedOut};
use teams_auth::token::TokenError;
use teams_core::Availability;
use teams_core::Outbox;
use teams_core::engine::{self, Action, Cause, EngineHandle, EngineOptions, Event, Parts, Push};
use teams_core::sync::CatchUpError;
use teams_mock::{AB_CHAT, CHAT_BASE, ChatServiceMock, LAB_A, LAB_B, TrouterMock};
use teams_proto::chat::MessageText;
use teams_proto::{Author, Client, Credentials, HttpTransport, Mri};
use teams_store::Store;
use teams_trouter::{Down, Options, Stop, Trouter, TrouterCredentials};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, watch};

use super::{AccountSession, Change, ConnectionState, Watched, change_of};
use crate::error::MobileError;
use crate::mobile::AccountInfo;

const WAIT: Duration = Duration::from_secs(30);

/// A JWT-shaped token, made up.
fn jwt(seed: &str) -> String {
    let body = format!("{seed}LoGtEsTtOkEnAbCdEf0123456789-_").repeat(5);
    format!("eyJ0eXAiOiJKV1QiLCJhbGciOiJSUzI1NiJ9.eyJ{body}.{body}")
}

struct Tokens {
    token: String,
    renewals: broadcast::Sender<Renewal>,
}

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }

    fn bearer_rejected(
        &self,
        _audience: &str,
        _rejected: &Secret,
    ) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.token.clone())))
    }
}

impl TrouterCredentials for Tokens {
    fn ic3(&self) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        future::ready(Ok(AccessToken {
            token: Secret::new(self.token.clone()),
            expires_at: SystemTime::now() + Duration::from_secs(7_200),
            scopes: Vec::new(),
        }))
    }

    fn ic3_after(&self, _old: &Secret) -> impl Future<Output = Result<AccessToken, TokenError>> + Send {
        self.ic3()
    }

    fn renewals(&self) -> broadcast::Receiver<Renewal> {
        self.renewals.subscribe()
    }
}

/// `me`'s engine against the mocks, its store in `dir`.
fn engine(mock: &ChatServiceMock, trouter: &TrouterMock, me: &str, dir: &std::path::Path) -> EngineHandle {
    let tokens = Arc::new(Tokens {
        token: mock.token(me).unwrap_or_else(|| jwt(me)),
        renewals: broadcast::channel(4).0,
    });
    let origin = mock.origin();
    let http = || {
        HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)
            .unwrap()
            .for_account(Mri::new(me))
    };
    let transport = Arc::new(http());
    let push = Trouter::with_mock_origin(Arc::clone(&transport), Arc::clone(&tokens), trouter.origin())
        .unwrap()
        .with_options(Options {
            backoff_base: Duration::from_millis(50),
            backoff_cap: Duration::from_millis(50),
            backoff_jitter_percent: 0,
            ..Options::default()
        });
    engine::start(Parts {
        calls: None,
        store: Store::open(&dir.join("store.sqlite")).unwrap(),
        client: Arc::new(Client::new(http())),
        outbox: Outbox::new(transport, Author::new(Mri::new(me), me)),
        push: Some(Push::new(push)),
        options: EngineOptions {
            tick: Duration::from_millis(50),
            ..EngineOptions::default()
        },
        known_names: Vec::new(),
    })
    .unwrap()
}

fn info(id: &str) -> AccountInfo {
    AccountInfo {
        id: id.to_owned(),
        upn: id.to_owned(),
        name: None,
        server: None,
        signed_in: true,
        running: false,
    }
}

/// Pulls until `wanted` takes a change.
async fn pull_until(session: &AccountSession, wanted: impl Fn(&Change) -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let changes = tokio::time::timeout_at(deadline, session.next_events(16))
            .await
            .expect("the change came in time")
            .expect("the engine runs");
        assert!((1..=16).contains(&changes.len()));
        if changes.iter().any(&wanted) {
            return;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_reaches_both_accounts_as_changes_and_a_stopped_session_says_so() {
    let mock = ChatServiceMock::start().await.unwrap();
    let trouter = mock.start_trouter().unwrap();
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let runtime = Handle::current();
    let a = AccountSession::over(
        info(LAB_A),
        engine(&mock, &trouter, LAB_A, a_dir.path()),
        None,
        &runtime,
    );
    let (signs_out, signed_out) = watch::channel(None);
    let b = AccountSession::over(
        info(LAB_B),
        engine(&mock, &trouter, LAB_B, b_dir.path()),
        Some(signed_out),
        &runtime,
    );
    assert!(b.info().running);
    assert!(!a.signed_out() && !b.signed_out() && !b.ended());

    let connected = Change::Connection {
        state: ConnectionState::Connected,
    };
    pull_until(&a, |change| *change == connected).await;
    pull_until(&b, |change| *change == connected).await;
    pull_until(&b, |change| *change == Change::Conversations).await;

    a.requests
        .write(Action::Send {
            conversation: AB_CHAT.into(),
            text: MessageText::plain("made-up hello").unwrap(),
        })
        .await
        .unwrap();
    let in_chat = |change: &Change| matches!(change, Change::Messages { conversation } if conversation == AB_CHAT);
    pull_until(&a, in_chat).await;
    pull_until(&b, in_chat).await;
    a.sync().await.unwrap();

    signs_out.send(Some(SignedOut::NotSignedIn)).unwrap();
    pull_until(&b, |change| *change == Change::SignedOut).await;
    assert!(b.signed_out());

    b.stop().await;
    b.stop().await;
    assert!(b.ended());
    loop {
        match b.next_events(16).await {
            Ok(_) => {}
            Err(error) => {
                assert_eq!(error, MobileError::Stopped);
                break;
            }
        }
    }
    assert_eq!(b.sync().await, Err(MobileError::Stopped));
    drop(signs_out);
    a.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_session_stops_its_engine_and_a_gone_session_state_is_left() {
    let mock = ChatServiceMock::start().await.unwrap();
    let trouter = mock.start_trouter().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (signs_out, signed_out) = watch::channel(None);
    let session = AccountSession::over(
        info(LAB_A),
        engine(&mock, &trouter, LAB_A, dir.path()),
        Some(signed_out),
        &Handle::current(),
    );
    drop(signs_out);
    pull_until(&session, |change| *change == Change::Conversations).await;
    drop(session);
    // the dropped session's pump stopped the engine and let its lock go: another engine starts on the store
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let store = Store::open(&dir.path().join("store.sqlite")).unwrap();
        if store.engine_lock().is_ok() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the engine's lock went in time");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_whose_pump_ended_by_itself_says_it_ended() {
    let mock = ChatServiceMock::start().await.unwrap();
    let trouter = mock.start_trouter().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let session = AccountSession::over(
        info(LAB_A),
        engine(&mock, &trouter, LAB_A, dir.path()),
        None,
        &Handle::current(),
    );
    pull_until(&session, |change| *change == Change::Conversations).await;
    assert!(!session.ended());
    // with no receiver, the next change ends the pump without a stop
    session.changes.lock().await.close();
    session
        .requests
        .write(Action::Send {
            conversation: AB_CHAT.into(),
            text: MessageText::plain("made-up hello").unwrap(),
        })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    while !session.ended() {
        assert!(tokio::time::Instant::now() < deadline, "the pump ended in time");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(session.stop.lock().unwrap().is_some());
}

#[test]
fn each_event_that_the_app_shows_makes_its_change() {
    let chat = || "19:made-up@thread.v2".to_owned();
    let mri = || "8:orgid:00000000-0000-4000-8000-00000000000a".to_owned();
    let cases = [
        (
            Event::Connected {
                endpoint: "made-up".to_owned(),
            },
            Some(Change::Connection {
                state: ConnectionState::Connected,
            }),
        ),
        (
            Event::Disconnected {
                down: Down::Closed,
                heard: None,
            },
            Some(Change::Connection {
                state: ConnectionState::Disconnected,
            }),
        ),
        (
            Event::PushStopped(Stop::Requested),
            Some(Change::Connection {
                state: ConnectionState::Stopped,
            }),
        ),
        (
            Event::Typing {
                conversation: chat(),
                from: Some(mri()),
                typing: true,
            },
            Some(Change::Typing {
                conversation: chat(),
                who: Some(mri()),
                on: true,
            }),
        ),
        (
            Event::ReadHorizon { conversation: chat() },
            Some(Change::Conversation { id: chat() }),
        ),
        (
            Event::ConversationChanged { conversation: chat() },
            Some(Change::Conversation { id: chat() }),
        ),
        (Event::Teams, Some(Change::Teams)),
        (
            Event::CatchUpFailed {
                cause: Cause::Retry,
                error: CatchUpError::TooManyPages,
            },
            Some(Change::CatchUpFailed),
        ),
        (
            Event::Presence {
                mri: mri(),
                availability: Availability::Unknown,
            },
            Some(Change::Presence { mri: mri() }),
        ),
        (Event::Profile { mri: mri() }, Some(Change::Person { mri: mri() })),
        (Event::Indexed { messages: 3 }, None),
    ];
    for (event, change) in cases {
        assert_eq!(change_of(&event), change, "{event:?}");
    }
}

#[tokio::test]
async fn a_pull_gives_each_change_once_and_every_typing_change() {
    let (queue, changes) = tokio::sync::mpsc::unbounded_channel();
    let typing = Change::Typing {
        conversation: "19:a".to_owned(),
        who: None,
        on: true,
    };
    for change in [
        Change::Teams,
        Change::Teams,
        typing.clone(),
        typing.clone(),
        Change::Conversations,
    ] {
        queue.send(change).unwrap();
    }
    let changes = tokio::sync::Mutex::new(changes);
    assert_eq!(
        super::pull(&changes, 3).await,
        Ok(vec![Change::Teams, typing.clone(), typing])
    );
    assert_eq!(super::pull(&changes, 0).await, Ok(vec![Change::Conversations]));
    drop(queue);
    assert_eq!(super::pull(&changes, 4).await, Err(MobileError::Stopped));
}

#[tokio::test]
async fn a_pull_ends_on_the_last_connection_state_of_its_batch() {
    let (queue, changes) = tokio::sync::mpsc::unbounded_channel();
    let state = |state| Change::Connection { state };
    for change in [
        state(ConnectionState::Connected),
        Change::Teams,
        state(ConnectionState::Disconnected),
        state(ConnectionState::Connected),
    ] {
        queue.send(change).unwrap();
    }
    let changes = tokio::sync::Mutex::new(changes);
    assert_eq!(
        super::pull(&changes, 8).await,
        Ok(vec![Change::Teams, state(ConnectionState::Connected)])
    );
}

#[test]
fn a_failed_teams_read_marks_the_teams_unreadable_until_a_read_goes() {
    let watched = Watched {
        rows: Arc::default(),
        teams_failed: Arc::default(),
    };
    let failed = Event::Failed {
        during: teams_core::READING_TEAMS,
        error: engine::EngineError::Stopped,
    };
    let change = change_of(&failed).unwrap();
    assert_eq!(change, Change::Teams);
    watched.note(&failed, &change);
    assert!(watched.teams_failed.load(std::sync::atomic::Ordering::SeqCst));
    watched.note(&Event::Teams, &Change::Teams);
    assert!(!watched.teams_failed.load(std::sync::atomic::Ordering::SeqCst));
}
