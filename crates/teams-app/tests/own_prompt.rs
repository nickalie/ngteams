//! The own-server steps of the sign-in screen (`teams_app::own_prompt`) over stand-in sign-ins and a wiremock server
//! behind a local TLS front: a new server is told apart from a wrong password, the first administrator is created
//! and signed in, and a password that must change is replaced on the server the account's entry names. Every value
//! is made up and nothing leaves loopback.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use std::cell::Cell;
use std::sync::LazyLock;

use serde_json::json;
use teams_app::accounts::{AccountFiles, OwnServer, PersonalAccount, PersonalPaths};
use teams_app::own_admin::{ADMIN_EXISTS, NewAdmin, WRONG_SETUP_CODE};
use teams_app::own_prompt::{Ended, OwnAccounts, OwnSteps, PASSWORD_CHANGED};
use teams_app::signin::OwnRefused;
use teams_auth::secrets::Secret;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[path = "support/tls.rs"]
mod tls;

const DANA: &str = "dana@own.example.test";

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
});

/// Stand-in sign-ins: each answers what the test set, and counts what it was asked.
struct Stand {
    files: AccountFiles,
    needs_admin: Result<Option<bool>, String>,
    signed: Result<(), OwnRefused>,
    asked_server: Cell<u32>,
    added: Cell<u32>,
    again: Cell<u32>,
}

impl Stand {
    fn new(dir: &tempfile::TempDir) -> Self {
        Self {
            files: AccountFiles::new(PersonalPaths::new(
                dir.path().join("config/ngteams"),
                dir.path().join("share/ngteams"),
            )),
            needs_admin: Ok(None),
            signed: Ok(()),
            asked_server: Cell::new(0),
            added: Cell::new(0),
            again: Cell::new(0),
        }
    }

    fn signed(&self, user: &str, server: &OwnServer) -> Result<PersonalAccount, OwnRefused> {
        self.signed.clone()?;
        Ok(self.files.ask_for_on(user, server).unwrap())
    }
}

impl OwnAccounts for Stand {
    fn files(&self) -> &AccountFiles {
        &self.files
    }

    fn needs_admin(&self, _server: &OwnServer) -> Result<Option<bool>, String> {
        self.asked_server.set(self.asked_server.get() + 1);
        self.needs_admin.clone()
    }

    fn add_own(&self, user: &str, server: &OwnServer, _password: &Secret) -> Result<PersonalAccount, OwnRefused> {
        self.added.set(self.added.get() + 1);
        self.signed(user, server)
    }

    fn sign_in_own(&self, account: &PersonalAccount, _password: &Secret) -> Result<PersonalAccount, OwnRefused> {
        self.again.set(self.again.get() + 1);
        self.signed(&account.upn, &account.own_server().unwrap())
    }
}

/// A wiremock own server behind its TLS front, its CA file in `dir`.
struct Own {
    backend: MockServer,
    origin: String,
    ca_file: String,
}

impl Own {
    fn start(dir: &tempfile::TempDir) -> Self {
        let authority = tls::authority();
        let backend = RT.block_on(MockServer::start());
        let origin = RT.block_on(tls::tls_front(&authority, &backend));
        Self {
            backend,
            origin,
            ca_file: tls::ca_file(dir, "ca.pem", &authority),
        }
    }

    fn server(&self) -> OwnServer {
        OwnServer::parse(&self.origin, &self.ca_file).unwrap()
    }

    fn mount(&self, verb: &str, at: &str, marker: &str, answer: ResponseTemplate) {
        RT.block_on(
            Mock::given(method(verb))
                .and(path(at))
                .and(body_string_contains(marker))
                .respond_with(answer)
                .mount(&self.backend),
        );
    }
}

fn refused(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"error": {"code": code, "message": "made-up refusal"}}))
}

fn steps(stand: Stand, again: Option<PersonalAccount>) -> OwnSteps<Stand> {
    OwnSteps { accounts: stand, again }
}

fn server() -> OwnServer {
    OwnServer::parse("https://chat.example.test", "").unwrap()
}

#[test]
fn the_screen_names_the_server_typed_or_the_one_of_the_account_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let added = steps(Stand::new(&dir), None);
    assert_eq!(added.server("chat.example.test/", ""), Ok(server()));
    assert!(added.server("http://chat.example.test", "").is_err());

    let account = added.accounts.files.ask_for_on(DANA, &server()).unwrap();
    let again = steps(Stand::new(&dir), Some(account));
    assert_eq!(again.server("https://other.example.test", ""), Ok(server()));
}

#[test]
fn a_new_server_is_told_apart_from_a_wrong_password() {
    let dir = tempfile::tempdir().unwrap();
    let password = Secret::new("made-up password");
    let mut stand = Stand::new(&dir);
    stand.needs_admin = Ok(Some(true));
    let added = steps(stand, None);
    assert_eq!(added.sign_in(&server(), DANA, &password), Ended::NeedsAdmin(true));
    assert_eq!(added.accounts.added.get(), 0);

    // a server that can't say signs in, and the sign-in says why
    let mut stand = Stand::new(&dir);
    stand.needs_admin = Err("can't be reached".to_owned());
    let added = steps(stand, None);
    assert!(matches!(added.sign_in(&server(), DANA, &password), Ended::Signed(account) if account.upn == DANA));

    // an account asked again never asks
    let account = added.accounts.files.ask_for_on(DANA, &server()).unwrap();
    let mut stand = Stand::new(&dir);
    stand.needs_admin = Ok(Some(false));
    let again = steps(stand, Some(account));
    assert!(matches!(again.sign_in(&server(), DANA, &password), Ended::Signed(_)));
    assert_eq!((again.accounts.asked_server.get(), again.accounts.again.get()), (0, 1));
}

#[test]
fn a_sign_in_ends_signed_asked_for_a_new_password_or_failed() {
    let dir = tempfile::tempdir().unwrap();
    let password = Secret::new("made-up password");
    let mut stand = Stand::new(&dir);
    stand.signed = Err(OwnRefused::PasswordMustChange);
    let added = steps(stand, None);
    assert_eq!(added.signed_in(&server(), DANA, &password), Ended::MustChangePassword);
    assert_eq!(
        added.signed_in_after_change(&server(), DANA, &password),
        Ended::Failed(PASSWORD_CHANGED.to_owned())
    );

    let mut stand = Stand::new(&dir);
    stand.signed = Err(OwnRefused::Said("The user name or password isn't right.".to_owned()));
    let added = steps(stand, None);
    assert_eq!(
        added.signed_in(&server(), DANA, &password),
        Ended::Failed("The user name or password isn't right.".to_owned())
    );
    assert_eq!(
        added.signed_in_after_change(&server(), DANA, &password),
        Ended::Failed(format!("The user name or password isn't right. {PASSWORD_CHANGED}"))
    );

    let added = steps(Stand::new(&dir), None);
    assert!(matches!(
        added.signed_in_after_change(&server(), DANA, &password),
        Ended::Signed(_)
    ));
}

#[test]
fn the_first_administrator_is_created_then_signed_in() {
    let dir = tempfile::tempdir().unwrap();
    let own = Own::start(&dir);
    let user = json!({"id": "u-dana", "upn": DANA, "display_name": "Dana", "enabled": true, "admin": true});
    own.mount("POST", "/api/admin/v1/setup", "wrong-code", refused(403, "SetupCode"));
    own.mount(
        "POST",
        "/api/admin/v1/setup",
        "",
        ResponseTemplate::new(201).set_body_json(user),
    );
    let password = Secret::new("made-up password");
    let new = |code| NewAdmin {
        code,
        upn: DANA,
        display_name: "Dana",
        password: &password,
    };
    let wrong = Secret::new("wrong-code");

    let added = steps(Stand::new(&dir), None);
    let failed = added.create_admin(&own.server(), new(Some(&wrong))).unwrap_err();
    assert_eq!((failed.words.as_str(), failed.code), (WRONG_SETUP_CODE, true));
    assert_eq!(added.create_admin(&own.server(), new(None)).unwrap().upn, DANA);

    // the account exists from here: a sign-in that fails leaves the setup form
    let mut stand = Stand::new(&dir);
    stand.signed = Err(OwnRefused::Said("made-up failure".to_owned()));
    let failed = steps(stand, None).create_admin(&own.server(), new(None)).unwrap_err();
    assert_eq!((failed.words.as_str(), failed.admin_exists), ("made-up failure", true));
    let mut stand = Stand::new(&dir);
    stand.signed = Err(OwnRefused::PasswordMustChange);
    let failed = steps(stand, None).create_admin(&own.server(), new(None)).unwrap_err();
    assert_eq!((failed.words.as_str(), failed.admin_exists), (ADMIN_EXISTS, true));
}

#[test]
fn a_password_that_must_change_is_replaced_on_the_server_the_entry_names() {
    let dir = tempfile::tempdir().unwrap();
    let own = Own::start(&dir);
    own.mount(
        "POST",
        "/api/account/v1/password",
        "\"current_password\":\"wrong\"",
        refused(401, "InvalidCredentials"),
    );
    own.mount(
        "POST",
        "/api/account/v1/password",
        "",
        ResponseTemplate::new(200).set_body_json(json!({})),
    );
    let (given, chosen) = (Secret::new("given"), Secret::new("chosen"));

    // typed without a CA file: the one an entry of that server and user names
    let added = steps(Stand::new(&dir), None);
    added
        .accounts
        .files
        .ask_for_on("DANA@own.example.test", &own.server())
        .unwrap();
    let changed = added.change_password(&own.origin, "", DANA, &given, &chosen).unwrap();
    assert_eq!(changed, own.server());
    // typed with one: that one
    assert_eq!(
        added.change_password(&own.origin, &own.ca_file, DANA, &given, &chosen),
        Ok(own.server())
    );
    assert_eq!(
        added
            .change_password(&own.origin, &own.ca_file, DANA, &Secret::new("wrong"), &chosen)
            .unwrap_err(),
        "The user name or password isn't right."
    );
    assert!(added.change_password("http://own", "", DANA, &given, &chosen).is_err());

    // asked again: the entry as `accounts.toml` holds it now, its CA file written in since the screen opened
    let other = tempfile::tempdir().unwrap();
    let again = steps(Stand::new(&other), None);
    let bare = OwnServer::parse(&own.origin, "").unwrap();
    let stale = again.accounts.files.ask_for_on(DANA, &bare).unwrap();
    let again = steps(Stand::new(&other), Some(stale));
    again.accounts.files.ask_for_on(DANA, &own.server()).unwrap();
    assert_eq!(
        again.change_password("https://typed.example.test", "", DANA, &given, &chosen),
        Ok(own.server())
    );
    std::fs::write(again.accounts.files.paths.accounts_file(), "not [ toml").unwrap();
    assert!(again.change_password(&own.origin, "", DANA, &given, &chosen).is_err());
    assert!(added.change_password(&own.origin, "", DANA, &given, &chosen).is_ok());
    std::fs::write(added.accounts.files.paths.accounts_file(), "not [ toml").unwrap();
    assert!(added.change_password(&own.origin, "", DANA, &given, &chosen).is_err());
    std::fs::remove_file(added.accounts.files.paths.accounts_file()).unwrap();

    let microsoft = PersonalAccount::new(
        "someone@example.test",
        "00000000-0000-4000-8000-0000000000ff",
        "00000000-0000-4000-8000-000000000001",
    )
    .unwrap();
    microsoft.save(&added.accounts.files.paths).unwrap();
    let not_own = steps(Stand::new(&dir), Some(microsoft));
    let said = not_own
        .change_password(&own.origin, "", DANA, &given, &chosen)
        .unwrap_err();
    assert!(said.ends_with("isn't an own server's account"), "{said}");
}
