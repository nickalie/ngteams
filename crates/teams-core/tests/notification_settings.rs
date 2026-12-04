//! The notification settings and the status follows through the engine (`teams_core::notification_settings`) against
//! the mock chat service and middle tier: the copy, a change through the outbox, the event of a copy that changed, a
//! write whose outcome is unknown, read-only mode, and the follow list. Every value is synthetic; no tenant is reached.

#![cfg(test)]

use std::future::{self, Future};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use teams_auth::secrets::Secret;
use teams_auth::token::TokenError;
use teams_core::engine::{self, Action, EngineError, EngineHandle, EngineOptions, Event, Parts};
use teams_core::{Command, Outbox, StatusFollow};
use teams_core::{ConversationSync, SyncError, enqueue, outcome_unknown};
use teams_mock::{CHAT_BASE, ChatServiceMock, LAB_A, LAB_B};
use teams_proto::{
    Author, Client, Credentials, EmailDelay, Failure, FollowStatus, HttpError, HttpTransport, Level, Mri,
    NotificationChange, NotificationSettings, Read, Request, Response, Transport,
};
use teams_store::{OutboxKind, OutboxState, Store, Team, TeamAbout};

const WAIT: Duration = Duration::from_secs(10);
const TENANT: &str = "00000000-0000-4000-8000-0000000000aa";

struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        self.bearer(audience)
    }
}

fn transport(mock: &ChatServiceMock, read_only: bool) -> HttpTransport<Tokens> {
    let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
    let transport = HttpTransport::with_mock_origin(tokens, CHAT_BASE, &mock.origin())
        .unwrap()
        .with_middle_tier(teams_mock::MIDDLE_TIER_BASE)
        .unwrap();
    if read_only { transport.read_only() } else { transport }
}

/// A write whose answer is lost after it reached the service.
struct LosesAnswers {
    inner: HttpTransport<Tokens>,
    lose: AtomicBool,
}

impl Transport for LosesAnswers {
    type Error = HttpError;

    fn read<R: Read>(&self, request: &R) -> impl Future<Output = Result<Response, HttpError>> + Send {
        self.inner.read(request)
    }

    fn send<R: Request>(&self, request: &R) -> impl Future<Output = Result<Response, HttpError>> + Send {
        self.inner.send(request)
    }

    async fn deliver<R: Request + Send>(&self, write: R) -> Result<Response, HttpError> {
        let answer = self.inner.deliver(write).await;
        if self.lose.load(Ordering::SeqCst) {
            return Err(HttpError::Failed(Failure::Timeout));
        }
        answer
    }
}

struct Engine {
    handle: EngineHandle,
    _dir: tempfile::TempDir,
}

fn engine(mock: &ChatServiceMock, read_only: bool) -> Engine {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    engine_over(mock, read_only, dir, store)
}

fn engine_over(mock: &ChatServiceMock, read_only: bool, dir: tempfile::TempDir, store: Store) -> Engine {
    let handle = engine::start(Parts {
        calls: None,
        store,
        client: Arc::new(Client::new(transport(mock, read_only))),
        outbox: Outbox::new(
            Arc::new(transport(mock, read_only)),
            Author::new(Mri::new(LAB_A), "Lab A"),
        ),
        push: None,
        options: EngineOptions {
            tick: Duration::from_millis(50),
            ..EngineOptions::default()
        },
        known_names: vec![(LAB_A.to_owned(), "Lab A".to_owned())],
    })
    .unwrap();
    Engine { handle, _dir: dir }
}

impl Engine {
    /// The first settings event that `wanted` accepts; the start's own read can come first.
    async fn changed(&mut self, wanted: impl Fn(&NotificationSettings) -> bool) -> NotificationSettings {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Some(Event::NotificationSettings(settings)) = self.handle.next_event().await
                    && wanted(&settings)
                {
                    return *settings;
                }
            }
        })
        .await
        .expect("the settings event did not come in time")
    }
}

#[tokio::test]
async fn a_change_goes_through_the_outbox_and_the_copy_follows_it() {
    let mock = ChatServiceMock::start().await.unwrap();
    let mut a = engine(&mock, false);
    assert_eq!(
        a.handle.notification_settings().await.unwrap(),
        NotificationSettings::default(),
        "an account with no own properties has the Teams defaults"
    );

    let row = a
        .handle
        .write(Action::NotificationSetting {
            change: NotificationChange::MissedActivityEmails(EmailDelay::Daily),
        })
        .await
        .unwrap();
    assert_eq!(
        (row.kind, row.state),
        (OutboxKind::NotificationSetting, OutboxState::Sent)
    );
    let changed = a
        .changed(|settings| settings.missed_activity_emails == EmailDelay::Daily)
        .await;
    assert_eq!(a.handle.notification_settings().await.unwrap(), changed);

    let row = a
        .handle
        .write(Action::NotificationSetting {
            change: NotificationChange::CalendarInvites(Level::Off),
        })
        .await
        .unwrap();
    assert_eq!(row.state, OutboxState::Sent);
    let changed = a.changed(|settings| settings.calendar_invites == Level::Off).await;
    assert_eq!(
        changed.missed_activity_emails,
        EmailDelay::Daily,
        "the other setting stays"
    );

    let puts: Vec<String> = mock
        .received_requests()
        .await
        .iter()
        .filter(|request| request.method.as_str() == "PUT" && request.url.path().ends_with("/users/ME/properties"))
        .map(|request| request.url.query().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(puts, ["name=userPersonalSettings", "name=userGraphSettings"]);
}

#[tokio::test]
async fn read_only_mode_changes_nothing() {
    let mock = ChatServiceMock::start().await.unwrap();
    let a = engine(&mock, true);
    let row = a
        .handle
        .write(Action::NotificationSetting {
            change: NotificationChange::MuteAll(true),
        })
        .await
        .unwrap();
    assert_eq!(row.state, OutboxState::Failed);
    assert!(
        mock.received_requests()
            .await
            .iter()
            .all(|request| request.method.as_str() == "GET")
    );
}

#[tokio::test]
async fn a_lost_answer_is_never_sent_again_and_a_fresh_read_checks_it() {
    let mock = ChatServiceMock::start().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    let outbox = Outbox::new(
        Arc::new(LosesAnswers {
            inner: transport(&mock, false),
            lose: AtomicBool::new(true),
        }),
        Author::new(Mri::new(LAB_A), "Lab A"),
    );
    let command = Command::NotificationSetting {
        change: NotificationChange::Previews(false),
    };
    let row = enqueue(&mut store, &command).unwrap();
    let row = outbox.send(&mut store, &NoSync, row.id).await.unwrap();
    assert_eq!(row.state, OutboxState::Failed);
    assert!(outcome_unknown(&row));
    outbox.send_due(&mut store, &NoSync).await.unwrap();
    let puts = mock
        .received_requests()
        .await
        .iter()
        .filter(|request| request.method.as_str() == "PUT")
        .count();
    assert_eq!(puts, 1);
    let check = Client::new(transport(&mock, false));
    let answer = check.read(&teams_proto::UserGraphSettingsRead).await.unwrap();
    let settings = NotificationSettings::from_answer(answer.status(), answer.body()).unwrap();
    assert!(!settings.previews, "the write arrived; only the read tells it");
}

#[tokio::test]
async fn the_follow_list_reads_tagged_contacts_and_an_unfollow_ends_one() {
    let mock = ChatServiceMock::start().await.unwrap();
    let a = engine(&mock, false);
    assert!(a.handle.status_follows().await.unwrap().is_empty());
    assert!(matches!(
        a.handle.write(Action::StatusFollow { mri: Mri::new(LAB_B) }).await,
        Err(EngineError::TenantUnknown)
    ));

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    let outbox = Outbox::new(Arc::new(transport(&mock, false)), Author::new(Mri::new(LAB_A), "Lab A"));
    let follow = Command::StatusFollow {
        mri: LAB_B.to_owned(),
        tenant: TENANT.to_owned(),
    };
    let row = enqueue(&mut store, &follow).unwrap();
    let row = outbox.send(&mut store, &NoSync, row.id).await.unwrap();
    assert_eq!((row.kind, row.state), (OutboxKind::StatusFollow, OutboxState::Sent));
    let contact = row.message_id.clone().expect("the new contact's id");
    let posted = mock
        .received_requests()
        .await
        .into_iter()
        .find(|request| request.method.as_str() == "POST" && request.url.path().ends_with("/beta/contactsv3/"))
        .unwrap();
    let request = FollowStatus::new(LAB_B, TENANT).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&posted.body).unwrap(),
        request.body().unwrap()
    );

    let follows = a.handle.status_follows().await.unwrap();
    assert_eq!(follows.len(), 1);
    assert_eq!(
        (follows[0].mri.as_str(), follows[0].contact.as_str()),
        (LAB_B, contact.as_str())
    );
    assert!(!format!("{:?}", follows[0]).contains('@'));
    let row = a
        .handle
        .write(Action::StatusUnfollow {
            follow: follows[0].clone(),
        })
        .await
        .unwrap();
    assert_eq!((row.kind, row.state), (OutboxKind::StatusUnfollow, OutboxState::Sent));
    assert!(a.handle.status_follows().await.unwrap().is_empty());

    let gone = StatusFollow {
        mri: LAB_B.to_owned(),
        contact: "made-up-missing-contact".to_owned(),
        email: None,
    };
    let row = a.handle.write(Action::StatusUnfollow { follow: gone }).await.unwrap();
    assert_eq!(row.state, OutboxState::Failed);
}

fn team(id: &str, tenant: &str, guest: bool) -> Team {
    Team {
        id: id.to_owned(),
        name: "Synthetic team".to_owned(),
        about: TeamAbout {
            tenant: tenant.to_owned(),
            guest,
            ..TeamAbout::default()
        },
        ..Team::default()
    }
}

#[tokio::test]
async fn a_follow_takes_the_tenant_of_a_stored_team_when_the_token_names_none() {
    let mock = ChatServiceMock::start().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    let teams = [
        team("19:guest@thread.tacv2", "00000000-0000-4000-8000-0000000000bb", true),
        team("19:home@thread.tacv2", TENANT, false),
    ];
    store.replace_teams(&teams, 1).unwrap();
    let a = engine_over(&mock, false, dir, store);

    let row = a
        .handle
        .write(Action::StatusFollow { mri: Mri::new(LAB_B) })
        .await
        .unwrap();

    assert_eq!((row.kind, row.state), (OutboxKind::StatusFollow, OutboxState::Sent));
    let posted = mock
        .received_requests()
        .await
        .into_iter()
        .find(|request| request.method.as_str() == "POST" && request.url.path().ends_with("/beta/contactsv3/"))
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&posted.body).unwrap(),
        FollowStatus::new(LAB_B, TENANT).unwrap().body().unwrap()
    );
    assert_eq!(a.handle.status_follows().await.unwrap().len(), 1);
}

/// A sync that has nothing to read: no settings or status row is ever looked for in a conversation.
struct NoSync;

impl ConversationSync for NoSync {
    fn sync_conversation<'a>(
        &'a self,
        _store: &'a mut Store,
        _conversation: &'a str,
    ) -> impl Future<Output = Result<(), SyncError>> + Send + 'a {
        future::ready(Ok(()))
    }
}
