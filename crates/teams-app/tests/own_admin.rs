//! An own server's account management (`teams_app::own_admin`) against a wiremock server behind a local TLS front
//! with a made-up certificate authority: the first administrator, a password that must change and what the user is
//! told of each refusal; the service of a signed-in administrator for Manage users and Manage apps, its token only on
//! the admin API, and what it says when the account is no administrator or has no token. Every value is made up and
//! nothing leaves loopback.

// test code throughout (its helpers unwrap like the tests do)
#![cfg(test)]

use std::sync::{Arc, LazyLock};

use serde_json::{Value, json};
use teams_app::accounts::{AccountFiles, OwnServer, PersonalAccount, PersonalPaths};
use teams_app::admin::{
    AdminProblem, AppAdmin as _, AppProblem, BotForm, NewAccount, SAME_PASSWORD, SHORT_PASSWORD, UserAdmin as _,
};
use teams_app::own_admin::{self, ADMIN_EXISTS, AdminService, NewAdmin, WRONG_SETUP_CODE};
use teams_auth::admin::{AppChanges, BotAuthMode, UserChanges};
use teams_auth::authz::{AuthzClient, Region};
use teams_auth::refresh::refresh_token_key;
use teams_auth::secrets::{MemorySecretStore, Secret, SecretStore as _};
use teams_auth::session::Session;
use teams_auth::token::{EntraConfig, TokenClient};
use wiremock::matchers::{body_string_contains, header, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[path = "support/tls.rs"]
mod tls;

const ADMIN: &str = "ada@own.example.test";
const DANA: &str = "dana@own.example.test";
const BEARER: &str = "Bearer made-up-access-token-0123456789";

/// The runtime the servers and the sessions' requests run on, as the app's run on the account's engine's.
static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap()
});

/// A wiremock own server behind its TLS front, and the account files of a test's own directory.
struct Own {
    backend: MockServer,
    server: OwnServer,
    files: AccountFiles,
    dir: tempfile::TempDir,
}

impl Own {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let authority = tls::authority();
        let backend = RT.block_on(MockServer::start());
        let origin = RT.block_on(tls::tls_front(&authority, &backend));
        let server = OwnServer::parse(&origin, &tls::ca_file(&dir, "ca.pem", &authority)).unwrap();
        let files = AccountFiles::new(PersonalPaths::new(
            dir.path().join("config/ngteams"),
            dir.path().join("share/ngteams"),
        ));
        Self {
            backend,
            server,
            files,
            dir,
        }
    }

    fn mount(&self, mock: Mock) {
        RT.block_on(mock.mount(&self.backend));
    }

    /// Answers `method path` with `answer`, only when the administrator's token comes with it.
    fn answer(&self, verb: &str, at: &str, answer: ResponseTemplate) {
        self.mount(
            Mock::given(method(verb))
                .and(path(at))
                .and(header("authorization", BEARER))
                .respond_with(answer),
        );
    }

    /// The service of [`ADMIN`], its refresh token stored and the token endpoint mounted.
    fn service(&self) -> AdminService<MemorySecretStore> {
        self.mount(
            Mock::given(method("POST"))
                .and(path_regex("/oauth2/v2.0/token$"))
                .and(body_string_contains("grant_type=refresh_token"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "token_type": "Bearer",
                    "scope": "https://api.spaces.skype.com/.default",
                    "expires_in": 3600,
                    "access_token": "made-up-access-token-0123456789",
                    "refresh_token": "made-up-refresh-token",
                }))),
        );
        let account = self.account();
        let store = MemorySecretStore::new();
        RT.block_on(store.put(&refresh_token_key(&account.id()), &Secret::new("made-up-refresh-token")))
            .unwrap();
        service_of(&account, store, RT.handle().clone()).unwrap()
    }

    fn account(&self) -> PersonalAccount {
        self.files.ask_for_on(ADMIN, &self.server).unwrap()
    }

    /// Asserts that no request outside the admin API and `/api/account/v1/me` carried a token.
    fn assert_token_only_on_admin_api(&self) {
        let requests = RT.block_on(self.backend.received_requests()).unwrap();
        let elsewhere: Vec<_> = requests
            .iter()
            .filter(|request| request.headers.contains_key("authorization"))
            .map(|request| request.url.path().to_owned())
            .filter(|at| !at.starts_with("/api/admin/v1/") && at != "/api/account/v1/me")
            .collect();
        assert!(elsewhere.is_empty(), "a token went to {elsewhere:?}");
    }
}

fn service_of(
    account: &PersonalAccount,
    store: MemorySecretStore,
    sessions: tokio::runtime::Handle,
) -> Option<AdminService<MemorySecretStore>> {
    let cloud = account.cloud().unwrap();
    let session = Session::new(
        account.id(),
        store,
        TokenClient::for_cloud(&cloud).unwrap(),
        AuthzClient::for_cloud(&cloud).unwrap(),
        Region::default(),
    );
    AdminService::of(account, Arc::new(session), sessions)
}

fn refused(status: u16, code: &str, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({"error": {"code": code, "message": message}}))
}

fn user(id: &str, upn: &str, admin: bool) -> Value {
    json!({
        "id": id,
        "upn": upn,
        "display_name": "Made-Up Person",
        "enabled": true,
        "admin": admin,
        "must_change_password": false,
    })
}

fn app(id: &str) -> Value {
    json!({
        "id": id,
        "name": "Notes",
        "enabled": true,
        "everyone": true,
        "source": "form",
        "bot": {"id": "b-1", "auth_mode": "signed"},
    })
}

fn new_admin<'a>(code: Option<&'a Secret>, password: &'a Secret) -> NewAdmin<'a> {
    NewAdmin {
        code,
        upn: ADMIN,
        display_name: "Ada Admin",
        password,
    }
}

#[test]
fn a_new_server_asks_for_its_first_administrator_and_gets_one() {
    let own = Own::start();
    own.mount(
        Mock::given(method("GET"))
            .and(path("/api/admin/v1/setup"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"needs_admin": true, "code_required": true})),
            ),
    );
    let setup = |marker: &str, answer: ResponseTemplate| {
        own.mount(
            Mock::given(method("POST"))
                .and(path("/api/admin/v1/setup"))
                .and(body_string_contains(marker))
                .respond_with(answer),
        );
    };
    setup("wrong-code", refused(403, "SetupCode", "the setup code is wrong"));
    setup(
        "right-code",
        ResponseTemplate::new(201).set_body_json(user("u-ada", ADMIN, true)),
    );
    setup("", refused(409, "AdminExists", "the server has an administrator"));
    assert_eq!(own_admin::needs_admin(&own.server), Ok(Some(true)));

    let password = Secret::new("made-up password");
    let (wrong, right) = (Secret::new("wrong-code"), Secret::new("right-code"));
    let refused = own_admin::create_first_admin(&own.server, new_admin(Some(&wrong), &password)).unwrap_err();
    assert_eq!(
        (refused.words.as_str(), refused.code, refused.admin_exists),
        (WRONG_SETUP_CODE, true, false)
    );
    assert_eq!(refused.to_string(), WRONG_SETUP_CODE);
    own_admin::create_first_admin(&own.server, new_admin(Some(&right), &password)).unwrap();
    let again = own_admin::create_first_admin(&own.server, new_admin(None, &password)).unwrap_err();
    assert_eq!(
        (again.words.as_str(), again.code, again.admin_exists),
        (ADMIN_EXISTS, false, true)
    );
}

#[test]
fn a_server_with_an_administrator_needs_none() {
    let own = Own::start();
    own.mount(
        Mock::given(method("GET"))
            .and(path("/api/admin/v1/setup"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"needs_admin": false, "code_required": true})),
            ),
    );
    assert_eq!(own_admin::needs_admin(&own.server), Ok(None));
}

#[test]
fn a_password_change_is_said_in_the_users_words() {
    let own = Own::start();
    let change = |marker: &str, answer: ResponseTemplate| {
        own.mount(
            Mock::given(method("POST"))
                .and(path("/api/account/v1/password"))
                .and(body_string_contains(marker))
                .respond_with(answer),
        );
    };
    change(
        "\"current_password\":\"wrong\"",
        refused(401, "InvalidCredentials", "no"),
    );
    change(
        "\"new_password\":\"chosen\"",
        ResponseTemplate::new(200).set_body_json(json!({})),
    );
    change("\"new_password\":\"same\"", refused(400, "SamePassword", "same"));
    change("\"new_password\":\"short\"", refused(400, "WeakPassword", "weak"));
    change("\"new_password\":\"upn\"", refused(400, "InvalidUpn", "upn"));
    change("\"new_password\":\"name\"", refused(400, "InvalidName", "name"));
    change(
        "\"new_password\":\"other\"",
        refused(400, "Unheard", "The server said so."),
    );
    change("\"new_password\":\"busy\"", ResponseTemplate::new(429));
    change("\"new_password\":\"odd\"", ResponseTemplate::new(500));

    let current = Secret::new("given");
    let said = |current: &Secret, new: &str| own_admin::change_password(&own.server, DANA, current, &Secret::new(new));
    assert_eq!(said(&current, "chosen"), Ok(()));
    assert_eq!(
        said(&Secret::new("wrong"), "chosen").unwrap_err(),
        "The user name or password isn't right."
    );
    assert_eq!(said(&current, "same").unwrap_err(), SAME_PASSWORD);
    assert_eq!(said(&current, "short").unwrap_err(), SHORT_PASSWORD);
    assert_eq!(said(&current, "upn").unwrap_err(), AdminProblem::InvalidUpn.words());
    assert_eq!(said(&current, "name").unwrap_err(), AdminProblem::InvalidName.words());
    assert_eq!(said(&current, "other").unwrap_err(), "The server said so.");
    assert_eq!(
        said(&current, "busy").unwrap_err(),
        "Too many attempts: wait a few minutes, then try again."
    );
    assert!(said(&current, "odd").unwrap_err().contains("500"));
}

#[test]
fn a_server_not_reached_not_trusted_or_without_its_ca_file_says_so() {
    let own = Own::start();
    let password = Secret::new("made-up password");
    let closed = OwnServer::parse("https://localhost:1", "").unwrap();
    let said = own_admin::needs_admin(&closed).unwrap_err();
    assert_eq!(said, "https://localhost:1 can't be reached.");
    let failed = own_admin::create_first_admin(&closed, new_admin(None, &password)).unwrap_err();
    assert!(failed.words.ends_with("can't be reached.") && !failed.code && !failed.admin_exists);

    let untrusted = OwnServer::parse(&own.server.origin, "").unwrap();
    let said = own_admin::needs_admin(&untrusted).unwrap_err();
    assert!(
        said.contains("certificate isn't trusted") && said.contains("Certificate authority file"),
        "{said}"
    );

    let missing = own.dir.path().join("nowhere.pem").display().to_string();
    let unread = OwnServer::parse(&own.server.origin, &missing).unwrap();
    assert!(own_admin::needs_admin(&unread).is_err());
    let failed = own_admin::create_first_admin(&unread, new_admin(None, &password)).unwrap_err();
    assert!(!failed.words.is_empty() && !failed.code && !failed.admin_exists);
    assert!(own_admin::change_password(&unread, DANA, &password, &password).is_err());
}

#[test]
fn an_administrator_manages_the_servers_users() {
    let own = Own::start();
    let service = own.service();
    own.answer(
        "GET",
        "/api/account/v1/me",
        ResponseTemplate::new(200).set_body_json(user("u-ada", ADMIN, true)),
    );
    own.mount(
        Mock::given(method("GET"))
            .and(path("/api/admin/v1/users"))
            .and(query_param("q", "dana"))
            .and(query_param("limit", "50"))
            .and(header("authorization", BEARER))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"users": [user("u-dana", DANA, false)], "next": null})),
            ),
    );
    own.mount(
        Mock::given(method("POST"))
            .and(path("/api/admin/v1/users"))
            .and(body_string_contains("taken@"))
            .respond_with(refused(409, "UpnTaken", "taken")),
    );
    own.answer(
        "POST",
        "/api/admin/v1/users",
        ResponseTemplate::new(201).set_body_json(user("u-dana", DANA, false)),
    );
    own.answer(
        "PATCH",
        "/api/admin/v1/users/u-dana",
        ResponseTemplate::new(200).set_body_json(user("u-dana", DANA, true)),
    );
    own.answer(
        "POST",
        "/api/admin/v1/users/u-dana/password",
        ResponseTemplate::new(204),
    );
    own.answer("DELETE", "/api/admin/v1/users/u-dana", ResponseTemplate::new(204));
    own.answer("DELETE", "/api/admin/v1/users/u-gone", refused(404, "NotFound", "gone"));

    assert!(format!("{service:?}").starts_with("AdminService"));
    assert_eq!(service.is_admin(), Ok(true));
    let found = service.list("dana", None).unwrap();
    assert_eq!((found.users.len(), found.next), (1, None));
    let new = |upn: &str| NewAccount {
        upn: upn.to_owned(),
        display_name: "Dana Doe".to_owned(),
        password: Secret::new("given horse battery"),
        admin: false,
        must_change_password: true,
    };
    assert_eq!(service.add(&new(DANA)).unwrap().id, "u-dana");
    assert_eq!(
        service.add(&new("taken@own.example.test")).unwrap_err(),
        AdminProblem::UpnTaken
    );
    let promote = UserChanges {
        admin: Some(true),
        ..UserChanges::default()
    };
    assert!(
        teams_app::admin::UserAdmin::change(&service, "u-dana", &promote)
            .unwrap()
            .admin
    );
    service
        .reset_password("u-dana", &Secret::new("chosen staple correct"), true)
        .unwrap();
    teams_app::admin::UserAdmin::delete(&service, "u-dana").unwrap();
    assert_eq!(
        teams_app::admin::UserAdmin::delete(&service, "u-gone").unwrap_err(),
        AdminProblem::NotFound
    );
    assert!(!*service.demoted().borrow());
    own.assert_token_only_on_admin_api();
}

#[test]
fn an_account_that_isnt_an_administrator_is_refused_and_demoted() {
    let own = Own::start();
    let service = own.service();
    own.answer(
        "GET",
        "/api/account/v1/me",
        ResponseTemplate::new(200).set_body_json(user("u-ada", ADMIN, false)),
    );
    own.answer("GET", "/api/admin/v1/users", refused(403, "NotAdmin", "no"));
    own.answer("GET", "/api/admin/v1/apps", refused(403, "NotAdmin", "no"));
    let demoted = service.demoted();
    assert_eq!(service.is_admin(), Ok(false));
    // a plain answer that says "no administrator" takes nothing away yet
    assert!(!*demoted.borrow());
    assert_eq!(service.list("", None).unwrap_err(), AdminProblem::NotAdmin);
    assert!(*demoted.borrow());
    assert!(service.apps().unwrap_err().not_admin());
    assert_eq!(service.serves_apps(), Err(AdminProblem::NotAdmin));
}

#[test]
fn an_administrator_manages_the_servers_apps() {
    let own = Own::start();
    let service = own.service();
    let made = || {
        let mut made = app("a-1");
        made["secret"] = json!("made-up-bot-secret");
        ResponseTemplate::new(201).set_body_json(made)
    };
    own.answer(
        "GET",
        "/api/admin/v1/apps",
        ResponseTemplate::new(200).set_body_json(json!({"apps": [app("a-1")]})),
    );
    own.answer("POST", "/api/admin/v1/apps", made());
    own.answer("POST", "/api/admin/v1/apps/package", made());
    own.answer(
        "PATCH",
        "/api/admin/v1/apps/a-1",
        ResponseTemplate::new(200).set_body_json(app("a-1")),
    );
    own.answer(
        "POST",
        "/api/admin/v1/apps/a-1/secret",
        ResponseTemplate::new(200).set_body_json(json!({"secret": "made-up-new-secret"})),
    );
    own.answer("DELETE", "/api/admin/v1/apps/a-1", ResponseTemplate::new(204));
    own.answer(
        "POST",
        "/api/admin/v1/apps/a-1/test",
        ResponseTemplate::new(200).set_body_json(json!({"delivered": true, "status": 200, "elapsed_ms": 5})),
    );
    own.answer(
        "GET",
        "/api/admin/v1/users",
        ResponseTemplate::new(200).set_body_json(json!({"users": [user("u-dana", DANA, false)]})),
    );
    own.mount(
        Mock::given(method("GET"))
            .and(path("/bot/v1/.well-known/openidconfiguration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"issuer": "https://own.example.test/bot"}))),
    );

    assert_eq!(service.serves_apps(), Ok(true));
    assert_eq!(service.apps().unwrap().len(), 1);
    let form = BotForm {
        name: "Notes".to_owned(),
        description: "Takes notes".to_owned(),
        endpoint: Some("https://bot.example.test/api/messages".to_owned()),
        auth_mode: BotAuthMode::Signed,
    };
    assert_eq!(
        service.register(&form).unwrap().secret.as_deref(),
        Some("made-up-bot-secret")
    );
    assert_eq!(service.upload(b"PK made-up".to_vec()).unwrap().app.id, "a-1");
    let off = AppChanges {
        enabled: Some(false),
        ..AppChanges::default()
    };
    assert_eq!(
        teams_app::admin::AppAdmin::change(&service, "a-1", &off).unwrap().id,
        "a-1"
    );
    assert_eq!(service.new_secret("a-1").unwrap(), "made-up-new-secret");
    assert!(service.test_activity("a-1").unwrap().delivered);
    assert_eq!(service.people("", None).unwrap().users.len(), 1);
    teams_app::admin::AppAdmin::delete(&service, "a-1").unwrap();
    let connection = service.connection().unwrap();
    assert_eq!(
        (connection.origin, connection.issuer.as_str()),
        (own.server.origin.clone(), "https://own.example.test/bot")
    );
    own.assert_token_only_on_admin_api();
}

#[test]
fn a_server_without_apps_or_busy_says_so() {
    let own = Own::start();
    let service = own.service();
    assert_eq!(service.serves_apps(), Ok(false), "a 404 is a server without apps");
    assert!(matches!(service.connection(), Err(AppProblem::Account(_))));

    let busy = Own::start();
    let service = busy.service();
    busy.answer("GET", "/api/admin/v1/apps", ResponseTemplate::new(429));
    assert_eq!(service.serves_apps(), Err(AdminProblem::Wait));
}

#[test]
fn an_account_without_a_token_is_signed_out() {
    let own = Own::start();
    // no refresh token stored: the session has no sign-in
    let service = service_of(&own.account(), MemorySecretStore::new(), RT.handle().clone()).unwrap();
    assert_eq!(service.is_admin(), Err(AdminProblem::SignedOut));
    assert_eq!(service.serves_apps(), Err(AdminProblem::SignedOut));
    assert_eq!(
        service.apps().unwrap_err(),
        AppProblem::Account(AdminProblem::SignedOut)
    );

    // the engine's runtime stopped: the account is being removed, or the app quits
    let engine = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let stopped = engine.handle().clone();
    drop(engine);
    let service = service_of(&own.account(), MemorySecretStore::new(), stopped).unwrap();
    assert_eq!(service.list("", None).unwrap_err(), AdminProblem::SignedOut);
}

#[test]
fn only_an_own_servers_account_has_a_service() {
    let account = PersonalAccount::new(
        "someone@example.test",
        "00000000-0000-4000-8000-0000000000ff",
        "00000000-0000-4000-8000-000000000001",
    )
    .unwrap();
    let session = Session::new(
        account.upn.clone(),
        MemorySecretStore::new(),
        TokenClient::new(EntraConfig::teams_native().with_authority("http://127.0.0.1:9/")).unwrap(),
        AuthzClient::with_endpoint("http://127.0.0.1:9/authz").unwrap(),
        Region::default(),
    );
    assert!(AdminService::of(&account, Arc::new(session), RT.handle().clone()).is_none());

    // an own server's account whose CA file is gone has none either
    let own = Own::start();
    let mut gone = own.account();
    gone.ca_file = Some(own.dir.path().join("gone.pem"));
    let session = Session::new(
        gone.id(),
        MemorySecretStore::new(),
        TokenClient::new(EntraConfig::teams_native().with_authority("http://127.0.0.1:9/")).unwrap(),
        AuthzClient::with_endpoint("http://127.0.0.1:9/authz").unwrap(),
        Region::default(),
    );
    assert!(AdminService::of(&gone, Arc::new(session), RT.handle().clone()).is_none());
}
