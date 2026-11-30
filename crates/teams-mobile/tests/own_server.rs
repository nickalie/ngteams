//! The facade against an in-process own server (`support/own_server.rs`): the own-server sign-in steps, the account
//! set with one engine per account, the event pull and the removal of an account. Made-up users only; nothing leaves
//! loopback.

mod support;

use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use futures_util::future::join;
use support::own_server::{OwnServer, PASSWORD};
use support::{TestResult, block_on, config, within, xor_platform};
use teams_mobile::{
    AccountInfo, AccountSession, Change, ConnectionState, Mobile, MobileError, NewAdminForm, OwnServerForm,
    OwnSignInEnd, Platform, PlatformError,
};

const ONE: &str = "one@example.test";
const TWO: &str = "two@example.test";

fn form(server: &OwnServer) -> OwnServerForm {
    OwnServerForm {
        address: server.origin.clone(),
        ca_file: server.ca_file.display().to_string(),
    }
}

fn signed(ended: OwnSignInEnd) -> TestResult<AccountInfo> {
    match ended {
        OwnSignInEnd::Signed { account } => Ok(account),
        other => Err(format!("not signed in: {other:?}").into()),
    }
}

fn sign_in(mobile: &Mobile, server: &OwnServer, user: &str) -> TestResult<AccountInfo> {
    let ended = block_on(mobile.own_sign_in(None, form(server), user.to_owned(), PASSWORD.to_owned()))?;
    signed(ended)
}

/// Pulls until `wanted` takes a change, within a minute.
fn pull_until(session: &AccountSession, wanted: impl Fn(&Change) -> bool) -> TestResult {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let changes = within(session.next_events(64))??;
        assert!(!changes.is_empty());
        if changes.iter().any(&wanted) {
            return Ok(());
        }
    }
    Err("the change did not come".into())
}

/// Pulls until the session stopped.
fn pull_until_stopped(session: &AccountSession) -> TestResult {
    loop {
        match within(session.next_events(64))? {
            Ok(_) => {}
            Err(MobileError::Stopped) => return Ok(()),
            Err(other) => return Err(format!("not stopped: {other}").into()),
        }
    }
}

#[test]
fn two_accounts_sign_in_run_side_by_side_tell_their_changes_and_go_one_by_one() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    server.add_user(TWO, "Two Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    let one = sign_in(&mobile, &server, ONE)?;
    assert_eq!(one.upn, ONE);
    assert_eq!(one.name.as_deref(), Some("One Example"));
    assert_eq!(one.server.as_deref(), Some(server.origin.as_str()));
    assert!(one.signed_in && !one.running);
    let two = sign_in(&mobile, &server, TWO)?;
    assert_eq!(block_on(mobile.accounts())?, vec![one.clone(), two.clone()]);

    let first = block_on(mobile.account(one.id.clone()))?;
    assert!(first.info().running);
    assert!(Arc::ptr_eq(&first, &block_on(mobile.account(one.id.to_uppercase()))?));
    assert!(Arc::ptr_eq(&first, &block_on(mobile.account(ONE.to_owned()))?));
    let second = block_on(mobile.account(two.id.clone()))?;
    let running: Vec<bool> = block_on(mobile.accounts())?
        .iter()
        .map(|account| account.running)
        .collect();
    assert_eq!(running, [true, true]);

    pull_until(&first, |change| {
        matches!(
            change,
            Change::Connection {
                state: ConnectionState::Connected
            } | Change::Conversations
        )
    })?;
    block_on(first.sync())?;
    block_on(second.sync())?;

    block_on(mobile.remove(one.id.clone()))?;
    pull_until_stopped(&first)?;
    assert_eq!(block_on(first.sync()), Err(MobileError::Stopped));
    assert_eq!(block_on(mobile.accounts())?, vec![AccountInfo { running: true, ..two }]);
    assert_eq!(block_on(mobile.remove(one.id.clone())), Err(MobileError::NotFound));
    assert_eq!(block_on(mobile.account(one.id)).err(), Some(MobileError::NotFound));
    Ok(())
}

#[test]
fn a_wrong_password_or_address_stores_nothing_and_says_why() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    let wrong = block_on(mobile.own_sign_in(None, form(&server), ONE.to_owned(), "wrong".to_owned()))?;
    assert!(
        matches!(&wrong, OwnSignInEnd::Failed { reason } if !reason.is_empty()),
        "{wrong:?}"
    );
    let address = OwnServerForm {
        address: "http://chat.example.test".to_owned(),
        ca_file: String::new(),
    };
    let bad = block_on(mobile.own_sign_in(None, address, ONE.to_owned(), PASSWORD.to_owned()))?;
    assert!(matches!(bad, OwnSignInEnd::Failed { .. }), "{bad:?}");
    assert!(block_on(mobile.accounts())?.is_empty());
    let unknown = block_on(mobile.own_sign_in(
        Some("nobody".to_owned()),
        form(&server),
        ONE.to_owned(),
        PASSWORD.to_owned(),
    ));
    assert_eq!(unknown, Err(MobileError::NotFound));
    Ok(())
}

#[test]
fn a_new_server_asks_for_its_first_administrator_and_signs_it_in() -> TestResult {
    let server = OwnServer::start()?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    let asked = block_on(mobile.own_sign_in(None, form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    let OwnSignInEnd::NeedsAdmin { code_required } = asked else {
        return Err(format!("no administrator asked: {asked:?}").into());
    };
    let admin = |code: Option<String>| NewAdminForm {
        code,
        user: ONE.to_owned(),
        display_name: "One Example".to_owned(),
        password: PASSWORD.to_owned(),
    };
    if code_required {
        let wrong = block_on(mobile.own_create_admin(form(&server), admin(Some("000000".to_owned()))))?;
        assert!(
            matches!(
                wrong,
                OwnSignInEnd::SetupFailed {
                    code: true,
                    admin_exists: false,
                    ..
                }
            ),
            "{wrong:?}"
        );
    }
    let created = block_on(mobile.own_create_admin(form(&server), admin(Some(server.setup_code()?))))?;
    assert_eq!(signed(created)?.upn, ONE);
    let again = block_on(mobile.own_create_admin(form(&server), admin(Some("000000".to_owned()))))?;
    assert!(
        matches!(again, OwnSignInEnd::SetupFailed { admin_exists: true, .. }),
        "{again:?}"
    );
    let bad = OwnServerForm {
        address: "http://chat.example.test".to_owned(),
        ca_file: String::new(),
    };
    let refused = block_on(mobile.own_create_admin(bad, admin(None)))?;
    assert!(matches!(refused, OwnSignInEnd::Failed { .. }), "{refused:?}");
    Ok(())
}

#[test]
fn a_password_that_must_change_is_replaced_then_signs_in() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user_to_change(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    let asked = block_on(mobile.own_sign_in(None, form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    assert_eq!(asked, OwnSignInEnd::MustChangePassword);
    let new = "a new password of some length".to_owned();
    let wrong =
        block_on(mobile.own_change_password(None, form(&server), ONE.to_owned(), "wrong".to_owned(), new.clone()))?;
    assert!(matches!(wrong, OwnSignInEnd::Failed { .. }), "{wrong:?}");
    let changed = block_on(mobile.own_change_password(None, form(&server), ONE.to_owned(), PASSWORD.to_owned(), new))?;
    assert_eq!(signed(changed)?.upn, ONE);
    Ok(())
}

#[test]
fn two_calls_at_once_for_one_account_start_one_engine() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;

    let (first, second) = block_on(join(mobile.account(one.id.clone()), mobile.account(ONE.to_owned())));
    assert!(Arc::ptr_eq(&first?, &second?));
    Ok(())
}

#[test]
fn an_account_that_signs_in_again_starts_a_new_engine() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;
    let old = block_on(mobile.account(one.id.clone()))?;

    let blank = OwnServerForm {
        address: String::new(),
        ca_file: String::new(),
    };
    let again = block_on(mobile.own_sign_in(Some(one.id.clone()), blank, ONE.to_owned(), PASSWORD.to_owned()))?;
    assert_eq!(signed(again)?.id, one.id);
    let new = block_on(mobile.account(one.id.clone()))?;
    pull_until_stopped(&old)?;
    assert!(!Arc::ptr_eq(&old, &new));
    Ok(())
}

#[test]
fn a_new_sign_in_of_a_running_account_stops_its_engine() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;
    let old = block_on(mobile.account(one.id.clone()))?;

    assert_eq!(sign_in(&mobile, &server, ONE)?.id, one.id);
    let new = block_on(mobile.account(one.id.clone()))?;
    pull_until_stopped(&old)?;
    assert!(!Arc::ptr_eq(&old, &new));
    Ok(())
}

/// The made-up key of [`Xor`](support::Xor), whose next seal waits once it is armed: a sign-in stays in flight while it
/// stores its tokens.
#[derive(Default)]
struct Gated {
    armed: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl Gated {
    /// Arms the next seal: it says on the first channel that it waits, and waits for the second.
    fn arm(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (reached, waits) = mpsc::channel();
        let (release, released) = mpsc::channel();
        *self.armed.lock().unwrap_or_else(PoisonError::into_inner) = Some((reached, released));
        (waits, release)
    }
}

impl Platform for Gated {
    fn seal(&self, plain: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        let armed = self.armed.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some((reached, released)) = armed {
            let _ = reached.send(());
            let _ = released.recv_timeout(Duration::from_secs(60));
        }
        support::Xor.seal(plain)
    }

    fn open(&self, sealed: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        support::Xor.open(sealed)
    }
}

/// Starts the engine of a signed-in account while a sign-in of it (`again` or a new one) stores its tokens: the engine
/// starts only after the sign-in, on the new tokens, and keeps running.
fn an_engine_waits_for_a_sign_in_in_flight(again: bool) -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let gated = Arc::new(Gated::default());
    let mobile = Mobile::open(&config(&dir, Arc::clone(&gated) as Arc<dyn Platform>))?;
    let one = sign_in(&mobile, &server, ONE)?;

    let (waits, release) = gated.arm();
    let again = again.then(|| one.id.clone());
    let ended = std::thread::scope(|scope| -> Result<_, String> {
        let signing =
            scope.spawn(|| block_on(mobile.own_sign_in(again, form(&server), ONE.to_owned(), PASSWORD.to_owned())));
        waits
            .recv_timeout(Duration::from_secs(60))
            .map_err(|error| error.to_string())?;
        let starting = scope.spawn(|| block_on(mobile.account(one.id.clone())));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !starting.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let started_in_flight = starting.is_finished();
        let _ = release.send(());
        let ended = signing.join().map_err(|_| "the sign-in panicked")?;
        let started = starting.join().map_err(|_| "the start panicked")?;
        Ok((started_in_flight, ended, started))
    })?;
    let (started_in_flight, ended, started) = ended;
    assert!(
        !started_in_flight,
        "an engine started on the tokens that the sign-in replaces"
    );
    assert_eq!(signed(ended?)?.id, one.id);
    let started = started?;
    assert!(Arc::ptr_eq(&started, &block_on(mobile.account(one.id.clone()))?));
    pull_until(&started, |change| {
        matches!(
            change,
            Change::Connection {
                state: ConnectionState::Connected
            }
        )
    })
}

#[test]
fn an_engine_waits_for_a_new_sign_in_in_flight() -> TestResult {
    an_engine_waits_for_a_sign_in_in_flight(false)
}

#[test]
fn an_engine_waits_for_a_sign_in_again_in_flight() -> TestResult {
    an_engine_waits_for_a_sign_in_in_flight(true)
}

/// A platform whose key is gone: it seals and opens nothing.
struct Lost;

impl Platform for Lost {
    fn seal(&self, _: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        Err(PlatformError::Key {
            reason: "gone".to_owned(),
        })
    }

    fn open(&self, _: Vec<u8>) -> Result<Vec<u8>, PlatformError> {
        Err(PlatformError::Unexpected)
    }
}

#[test]
fn an_account_whose_tokens_cannot_be_opened_or_stored_is_signed_out() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;
    drop(mobile);

    let lost = Mobile::open(&config(&dir, Arc::new(Lost)))?;
    assert_eq!(
        block_on(lost.account(one.id.clone())).err(),
        Some(MobileError::SignedOut)
    );
    let ended = block_on(lost.own_sign_in(Some(one.id), form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    assert!(matches!(ended, OwnSignInEnd::Failed { .. }), "{ended:?}");
    Ok(())
}

#[test]
fn a_signed_out_account_stays_signed_out_until_it_signs_in_again() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;
    let session = block_on(mobile.account(one.id.clone()))?;

    block_on(mobile.sign_out(one.id.clone()))?;
    pull_until_stopped(&session)?;
    let held = block_on(mobile.accounts())?;
    assert_eq!(held.len(), 1);
    assert!(held[0].signed_in && !held[0].running, "{held:?}");
    assert_eq!(
        block_on(mobile.account(one.id.clone())).err(),
        Some(MobileError::SignedOut)
    );
    // a second sign-out finds no tokens to delete, and that is no error
    block_on(mobile.sign_out(one.id.clone()))?;

    let again = block_on(mobile.own_sign_in(Some(one.id.clone()), form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    assert_eq!(signed(again)?.id, one.id);
    let session = block_on(mobile.account(one.id.clone()))?;
    pull_until(&session, |change| {
        *change
            == Change::Connection {
                state: ConnectionState::Connected,
            }
    })?;
    assert_eq!(
        block_on(mobile.sign_out("nobody@example.test".to_owned())).err(),
        Some(MobileError::NotFound)
    );
    Ok(())
}

#[test]
fn the_address_of_a_new_server_tells_that_it_needs_its_first_administrator() -> TestResult {
    let server = OwnServer::start()?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;

    assert_eq!(block_on(mobile.own_needs_admin(form(&server))), Some(true));
    server.add_admin()?;
    assert_eq!(block_on(mobile.own_needs_admin(form(&server))), None);
    let not_a_server = OwnServerForm {
        address: "http://chat.example.test".to_owned(),
        ca_file: String::new(),
    };
    assert_eq!(block_on(mobile.own_needs_admin(not_a_server)), None);
    let gone = form(&server);
    drop(server);
    assert_eq!(block_on(mobile.own_needs_admin(gone)), None);
    Ok(())
}
