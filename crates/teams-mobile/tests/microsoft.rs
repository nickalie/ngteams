//! The facade's Microsoft 365 sign-in against a made-up Entra on loopback (`support/fake_entra.rs`): the page is asked
//! for through the host gate as the app's `WebView` asks for it, and each request is decided by the facade's guard. The
//! redirect is caught, the code redeemed and the tokens sealed; a closed page, a refused identity provider and a page
//! that failed store nothing. Made-up accounts only; nothing leaves loopback.

#[expect(dead_code, reason = "this binary needs no own server")]
mod support;

#[path = "support/fake_entra.rs"]
mod fake_entra;

use std::path::Path;

use base64::Engine as _;
use std::time::Duration;

use fake_entra::{FEDERATED, FakeEntra, IDP_HOST, MS_ACCESS_TOKEN, MS_NAME, MS_USER, STAY};
use support::{TestResult, block_on, config, within, xor_platform};
use teams_mobile::{
    AccountInfo, ClockRecord, MicrosoftSignIn, MicrosoftSignInEnd, Mobile, MobileError, PageVerdict, SignInPage,
};

fn facade(dir: &tempfile::TempDir, entra: &FakeEntra) -> TestResult<std::sync::Arc<Mobile>> {
    let mobile = Mobile::open(&config(dir, xor_platform()))?;
    mobile.use_test_microsoft(&entra.origin, &entra.ca_pem()?)?;
    Ok(mobile)
}

/// The page's own client: every connection through the host gate, the made-up Entra's authority trusted, no redirect
/// followed (the page asks the guard first).
fn page_client(page: &SignInPage, entra: &FakeEntra) -> TestResult<reqwest::Client> {
    let ca = reqwest::Certificate::from_pem(entra.ca_pem()?.as_bytes())?;
    Ok(reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(&page.proxy)?)
        .tls_certs_only([ca])
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()?)
}

fn state_of(authorize: &str) -> TestResult<String> {
    let url = url_of(authorize)?;
    Ok(url
        .query_pairs()
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned())
        .ok_or("no state")?)
}

fn url_of(text: &str) -> TestResult<reqwest::Url> {
    Ok(reqwest::Url::parse(text)?)
}

fn signed(end: MicrosoftSignInEnd) -> TestResult<AccountInfo> {
    match end {
        MicrosoftSignInEnd::Signed { account } => Ok(account),
        other => Err(format!("not signed in: {other:?}").into()),
    }
}

fn failed(end: MicrosoftSignInEnd) -> TestResult<String> {
    match end {
        MicrosoftSignInEnd::Failed { reason } => Ok(reason),
        other => Err(format!("not a failure: {other:?}").into()),
    }
}

/// Every file under `dir`, read.
fn files_under(dir: &Path) -> TestResult<Vec<Vec<u8>>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(files_under(&path)?);
        } else {
            found.push(std::fs::read(&path)?);
        }
    }
    Ok(found)
}

fn holds(haystack: &[u8], needle: &str) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle.as_bytes())
}

/// The page loads through the gate, which opens a tunnel to the made-up Entra alone; a picture off the bound and an
/// unclassified post are refused.
fn load_the_page(
    sign_in: &MicrosoftSignIn,
    page: &SignInPage,
    entra: &FakeEntra,
    web: &tokio::runtime::Runtime,
) -> TestResult<reqwest::Client> {
    assert_eq!(page.script, teams_app::signin_bound::page::PAGE_SCRIPT);
    assert_eq!(sign_in.decide("GET", &page.authorize, true), PageVerdict::Allow);
    let client = page_client(page, entra)?;
    let html = web.block_on(async { client.get(&page.authorize).send().await?.text().await })?;
    assert!(html.contains(MS_USER), "{html}");

    let decoy = format!("https://127.0.0.1:{}/pixel.gif", entra.decoy_port);
    assert_eq!(sign_in.decide("GET", &decoy, false), PageVerdict::Deny);
    assert!(web.block_on(async { client.get(&decoy).send().await }).is_err());
    assert_eq!(entra.decoy_hits(), 0);
    assert_eq!(
        sign_in.decide("POST", &format!("{}/elsewhere", entra.origin), true),
        PageVerdict::Deny
    );
    Ok(client)
}

/// The sign-in form goes (the made-up Entra's own rule) and answers the redirect, which the guard catches.
fn send_the_form(
    sign_in: &MicrosoftSignIn,
    page: &SignInPage,
    entra: &FakeEntra,
    client: &reqwest::Client,
    web: &tokio::runtime::Runtime,
) -> TestResult {
    let login = format!("{}/login", entra.origin);
    assert_eq!(sign_in.decide("post", &login, true), PageVerdict::Allow);
    let state = state_of(&page.authorize)?;
    let form = client
        .post(&login)
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!("state={state}&locked=1"));
    let answer = web.block_on(async { form.send().await })?;
    assert_eq!(answer.status(), reqwest::StatusCode::FOUND);
    let redirect = answer
        .headers()
        .get(reqwest::header::LOCATION)
        .ok_or("no redirect")?
        .to_str()?
        .to_owned();
    assert!(redirect.starts_with(teams_auth::token::NATIVE_CLIENT_REDIRECT));
    assert_eq!(sign_in.decide("GET", &redirect, true), PageVerdict::Redirect);
    Ok(())
}

/// The account's tokens are sealed (no file holds one in the clear), and its engine starts on the made-up Entra.
fn check_the_account(mobile: &Mobile, dir: &Path, account: &AccountInfo) -> TestResult {
    let sealed = files_under(&dir.join("files/secrets"))?;
    assert!(!sealed.is_empty());
    assert!(sealed.iter().all(|bytes| !holds(bytes, "made-up-refresh-token")));
    assert_eq!(within(mobile.accounts())??, vec![account.clone()]);
    let session = within(mobile.account(account.id.clone()))??;
    assert_eq!(session.info().upn, MS_USER);
    within(mobile.remove(account.id.clone()))??;
    Ok(())
}

#[test]
fn a_sign_in_through_the_gated_page_catches_the_redirect_and_seals_the_tokens() -> TestResult {
    let entra = FakeEntra::start()?;
    let dir = tempfile::tempdir()?;
    let mobile = facade(&dir, &entra)?;
    assert!(teams_mobile::test_support());

    let sign_in = mobile.microsoft_sign_in(MS_USER.to_owned())?;
    let page = within(sign_in.page())?.ok_or("no page")?;
    assert!(
        page.authorize
            .starts_with(&format!("{}/oauth2/v2.0/authorize?", entra.origin))
    );
    assert!(page.proxy.starts_with("http://127.0.0.1:"));
    let authorize = url_of(&page.authorize)?;
    let hint = authorize.query_pairs().find(|(key, _)| key == "login_hint");
    assert_eq!(hint.map(|(_, value)| value.into_owned()).as_deref(), Some(MS_USER));
    // the page shows the same request again when the app asks again
    assert_eq!(within(sign_in.page())?, Some(page.clone()));

    // the page's client runs on a runtime of the test's own, as the WebView's network runs on its own threads
    let web = tokio::runtime::Runtime::new()?;
    let client = load_the_page(&sign_in, &page, &entra, &web)?;
    send_the_form(&sign_in, &page, &entra, &client, &web)?;

    let account = signed(within(sign_in.finish())??)?;
    assert_eq!(
        (account.upn.as_str(), account.name.as_deref()),
        (MS_USER, Some(MS_NAME))
    );
    assert_eq!(account.server, None);
    assert!(account.signed_in);
    assert!(matches!(within(sign_in.finish())?, Err(MobileError::Stopped)));
    // the page is over: nothing more goes through
    assert_eq!(sign_in.decide("GET", &page.authorize, true), PageVerdict::Deny);
    assert_eq!(within(sign_in.page())?, None);
    sign_in.close_page();
    check_the_account(&mobile, dir.path(), &account)
}

fn clock() -> ClockRecord {
    ClockRecord {
        now_ms: 1_700_000_000_000,
        zone: "UTC".to_owned(),
        utc_offset_minutes: 0,
        twelve_hour: false,
    }
}

/// Signs in [`MS_USER`] through the gated page, as the app's window does.
fn sign_in_ms_user(mobile: &Mobile, entra: &FakeEntra) -> TestResult<AccountInfo> {
    let sign_in = mobile.microsoft_sign_in(MS_USER.to_owned())?;
    let page = within(sign_in.page())?.ok_or("no page")?;
    let web = tokio::runtime::Runtime::new()?;
    let client = load_the_page(&sign_in, &page, entra, &web)?;
    send_the_form(&sign_in, &page, entra, &client, &web)?;
    signed(within(sign_in.finish())??)
}

#[test]
fn the_microsoft_account_s_chats_load_from_the_chat_service_that_authz_names() -> TestResult {
    let entra = FakeEntra::start()?;
    let services = tokio::runtime::Runtime::new()?;
    let cloud = teams_auth::cloud::Cloud::own(&entra.origin)?;
    let mock = services.block_on(teams_mock::ChatServiceMock::start_for_cloud(cloud))?;
    assert!(mock.set_token(teams_mock::LAB_A, MS_ACCESS_TOKEN));
    let oid = teams_mock::LAB_A.trim_start_matches("8:orgid:");
    entra.chat_through(&mock.origin(), oid);
    let dir = tempfile::tempdir()?;
    let mobile = facade(&dir, &entra)?;

    entra.chat_service_answers(false);
    let account = sign_in_ms_user(&mobile, &entra)?;
    let session = within(mobile.account(account.id.clone()))??;
    assert!(
        within(session.sync())?.is_err(),
        "a sync against a chat service that is down"
    );
    entra.chat_service_answers(true);
    within(session.sync())??;
    let list = within(session.chats(clock()))??;
    assert!(
        !list.chats.is_empty() || !list.favorites.is_empty(),
        "no chats of the mock's account"
    );
    within(mobile.remove(account.id))??;
    Ok(())
}

/// The identity provider's page of `entra`: on [`IDP_HOST`], on the made-up Entra's port.
fn idp_url(entra: &FakeEntra) -> String {
    format!("{}/adfs/ls/?made-up=1", entra.origin.replace("127.0.0.1", IDP_HOST))
}

/// A navigation to the identity provider is refused, and the close names its host (the host alone). No entry stays.
/// Only that host can then be added. A sign-in that fails after that keeps the entry, signed out, with the host. The
/// next sign-in has the host in its bound: its page goes through the gate to the identity provider, which sends the
/// form back to the made-up Entra, and the sign-in finishes. The entry keeps the host.
fn refused_host_is_added_only_after_its_refusal(mobile: &Mobile, dir: &Path, entra: &FakeEntra) -> TestResult {
    assert!(matches!(
        block_on(mobile.add_idp_host(FEDERATED.to_owned(), IDP_HOST.to_owned())),
        Err(MobileError::Refused { .. })
    ));
    let federated = mobile.microsoft_sign_in(FEDERATED.to_owned())?;
    within(federated.page())?.ok_or("no page")?;
    let idp = idp_url(entra);
    assert_eq!(federated.decide("GET", &idp, false), PageVerdict::Deny);
    assert_eq!(federated.decide("GET", &idp, true), PageVerdict::Deny);
    federated.close_page();
    assert_eq!(
        within(federated.finish())??,
        MicrosoftSignInEnd::HostRefused {
            host: IDP_HOST.to_owned()
        }
    );
    assert!(block_on(mobile.accounts())?.is_empty(), "the refused entry goes");
    assert!(matches!(
        block_on(mobile.add_idp_host(FEDERATED.to_owned(), "other.example.test".to_owned())),
        Err(MobileError::Refused { .. })
    ));
    block_on(mobile.add_idp_host(FEDERATED.to_owned(), IDP_HOST.to_owned()))?;
    let accounts = std::fs::read_to_string(dir.join("files/config/accounts.toml"))?;
    assert!(
        accounts.contains(&format!("idp_hosts = [\"{IDP_HOST}\"]")),
        "{accounts}"
    );
    // one confirmation adds one host one time
    assert!(block_on(mobile.add_idp_host(FEDERATED.to_owned(), IDP_HOST.to_owned())).is_err());

    a_failed_sign_in_keeps_the_entry_and_its_host(mobile, dir)?;

    let again = mobile.microsoft_sign_in(FEDERATED.to_owned())?;
    let page = within(again.page())?.ok_or("no page")?;
    let account = sign_in_through_the_identity_provider(&again, &page, entra)?;
    assert_eq!(account.upn, FEDERATED);
    assert!(account.signed_in);
    let kept = std::fs::read_to_string(dir.join("files/config/accounts.toml"))?;
    assert!(
        kept.contains(&format!("idp_hosts = [\"{IDP_HOST}\"]")),
        "the signed-in entry keeps the added host: {kept}"
    );
    within(mobile.remove(FEDERATED.to_owned()))??;
    Ok(())
}

/// A sign-in that the user closes after "Add and continue" fails, and its entry stays, signed out, with the host.
fn a_failed_sign_in_keeps_the_entry_and_its_host(mobile: &Mobile, dir: &Path) -> TestResult {
    let closed = mobile.microsoft_sign_in(FEDERATED.to_owned())?;
    within(closed.page())?.ok_or("no page")?;
    closed.close_page();
    failed(within(closed.finish())??)?;
    let kept = std::fs::read_to_string(dir.join("files/config/accounts.toml"))?;
    assert!(
        kept.contains(&format!("idp_hosts = [\"{IDP_HOST}\"]")),
        "a failed sign-in keeps the added host: {kept}"
    );
    let accounts = block_on(mobile.accounts())?;
    assert!(
        accounts
            .iter()
            .any(|account| account.upn == FEDERATED && !account.signed_in),
        "a failed sign-in keeps the entry, signed out: {accounts:?}"
    );
    Ok(())
}

/// The page goes to the identity provider, now on the bound, through the gate (the test bound reaches its host on
/// loopback). Its form goes back to the made-up Entra, and the guard catches the redirect.
fn sign_in_through_the_identity_provider(
    sign_in: &MicrosoftSignIn,
    page: &SignInPage,
    entra: &FakeEntra,
) -> TestResult<AccountInfo> {
    let web = tokio::runtime::Runtime::new()?;
    let client = page_client(page, entra)?;
    assert_eq!(sign_in.decide("GET", &page.authorize, true), PageVerdict::Allow);
    let html = web.block_on(async { client.get(&page.authorize).send().await?.text().await })?;
    let state = state_of(&page.authorize)?;
    let idp = format!("{}&state={state}", idp_url(entra));
    assert!(html.contains(&idp), "{html}");
    assert_eq!(sign_in.decide("GET", &idp, true), PageVerdict::Allow);
    let html = web.block_on(async { client.get(&idp).send().await?.text().await })?;
    let login = format!("{}/login", entra.origin);
    assert!(html.contains(&format!("action=\"{login}\"")), "{html}");
    assert_eq!(sign_in.decide("POST", &login, true), PageVerdict::Allow);
    let form = client
        .post(&login)
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!("state={state}&locked=1"));
    let answer = web.block_on(async { form.send().await })?;
    let redirect = answer
        .headers()
        .get(reqwest::header::LOCATION)
        .ok_or("no redirect")?
        .to_str()?
        .to_owned();
    assert_eq!(sign_in.decide("GET", &redirect, true), PageVerdict::Redirect);
    signed(within(sign_in.finish())??)
}

/// A refused host that the user did not add ("Don't add") cannot be added after a later sign-in that refused no host.
fn a_refused_host_not_added_goes_with_the_next_sign_in(mobile: &Mobile, entra: &FakeEntra) -> TestResult {
    let federated = mobile.microsoft_sign_in(FEDERATED.to_owned())?;
    within(federated.page())?.ok_or("no page")?;
    assert_eq!(federated.decide("GET", &idp_url(entra), true), PageVerdict::Deny);
    federated.close_page();
    assert!(matches!(
        within(federated.finish())??,
        MicrosoftSignInEnd::HostRefused { .. }
    ));
    let next = mobile.microsoft_sign_in(FEDERATED.to_owned())?;
    within(next.page())?.ok_or("no page")?;
    next.close_page();
    failed(within(next.finish())??)?;
    assert!(matches!(
        block_on(mobile.add_idp_host(FEDERATED.to_owned(), IDP_HOST.to_owned())),
        Err(MobileError::Refused { .. })
    ));
    Ok(())
}

#[test]
fn a_closed_page_and_a_failed_page_store_nothing_and_an_added_host_lets_the_sign_in_finish() -> TestResult {
    let entra = FakeEntra::start()?;
    let dir = tempfile::tempdir()?;
    let mobile = facade(&dir, &entra)?;

    let stay = mobile.microsoft_sign_in(STAY.to_owned())?;
    let page = within(stay.page())?.ok_or("no page")?;
    assert_eq!(stay.decide("GET", &page.authorize, true), PageVerdict::Allow);
    stay.close_page();
    let reason = failed(within(stay.finish())??)?;
    assert!(reason.contains("closed before the sign-in finished"), "{reason}");
    assert!(
        block_on(mobile.accounts())?.is_empty(),
        "the account that signed in nowhere goes"
    );

    refused_host_is_added_only_after_its_refusal(&mobile, dir.path(), &entra)?;
    a_refused_host_not_added_goes_with_the_next_sign_in(&mobile, &entra)?;

    let broken = mobile.microsoft_sign_in(MS_USER.to_owned())?;
    within(broken.page())?.ok_or("no page")?;
    broken.fail("the page's web process ended".to_owned());
    // a later close does not change the answer
    broken.close_page();
    let reason = failed(within(broken.finish())??)?;
    assert!(reason.contains("the page's web process ended"), "{reason}");

    // a sign-in that the app gives up before its page opens shows no page
    let early = mobile.microsoft_sign_in(STAY.to_owned())?;
    early.close_page();
    let reason = failed(within(early.finish())??)?;
    assert!(reason.contains("closed before the sign-in finished"), "{reason}");
    assert!(matches!(
        mobile.microsoft_sign_in("not an account".to_owned()),
        Err(MobileError::Refused { .. })
    ));
    Ok(())
}

#[test]
fn only_the_made_up_entra_s_certificate_is_trusted_and_a_bad_target_is_refused() -> TestResult {
    let entra = FakeEntra::start()?;
    let dir = tempfile::tempdir()?;
    let mobile = facade(&dir, &entra)?;
    let sign_in = mobile.microsoft_sign_in(STAY.to_owned())?;
    within(sign_in.page())?.ok_or("no page")?;
    let pem = std::fs::read_to_string(&entra.cert_file)?;
    let der = rustls_der(&pem)?;
    assert!(sign_in.trusts_certificate(der));
    assert!(!sign_in.trusts_certificate(b"made-up bytes".to_vec()));
    sign_in.close_page();
    failed(within(sign_in.finish())??)?;

    let pem = entra.ca_pem()?;
    for (origin, pem) in [
        ("not a URL", pem.as_str()),
        ("https://example.test:8443", pem.as_str()),
        ("https://127.0.0.1", pem.as_str()),
        ("http://127.0.0.1:8443", pem.as_str()),
        (entra.origin.as_str(), "no PEM here"),
    ] {
        assert!(
            matches!(mobile.use_test_microsoft(origin, pem), Err(MobileError::Refused { .. })),
            "{origin}"
        );
    }
    Ok(())
}

#[test]
fn without_a_made_up_entra_the_page_is_microsoft_s_and_a_close_sends_nothing() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let sign_in = mobile.microsoft_sign_in(MS_USER.to_owned())?;
    let page = within(sign_in.page())?.ok_or("no page")?;
    assert!(
        page.authorize
            .starts_with("https://login.microsoftonline.com/organizations/oauth2/v2.0/authorize?")
    );
    assert!(page.authorize.contains(teams_auth::token::TEAMS_NATIVE_CLIENT_ID));
    // the bound is Entra's: its sign-in host goes, a Teams host does not, and Microsoft's page never sees a certificate
    // that the system does not trust
    assert_eq!(sign_in.decide("GET", &page.authorize, true), PageVerdict::Allow);
    assert_eq!(
        sign_in.decide("GET", "https://teams.microsoft.com/", true),
        PageVerdict::Deny
    );
    assert!(!sign_in.trusts_certificate(Vec::new()));
    sign_in.close_page();
    let reason = failed(within(sign_in.finish())??)?;
    assert!(reason.contains("closed before the sign-in finished"), "{reason}");
    Ok(())
}

/// The DER of the first certificate in `pem`.
fn rustls_der(pem: &str) -> TestResult<Vec<u8>> {
    let body: String = pem
        .lines()
        .skip_while(|line| !line.starts_with("-----BEGIN CERTIFICATE"))
        .skip(1)
        .take_while(|line| !line.starts_with("-----END"))
        .collect();
    Ok(base64::engine::general_purpose::STANDARD.decode(body)?)
}
