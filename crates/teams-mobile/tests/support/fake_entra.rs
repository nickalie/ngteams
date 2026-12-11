//! A made-up Entra on loopback for the Microsoft 365 sign-in of the facade's tests and of the e2e harness: TLS with a
//! certificate that a made-up certificate authority signed, an authorize page, a sign-in form, a token endpoint and an
//! authz. Its tokens and accounts are made up, and nothing leaves loopback.
//!
//! - `GET /oauth2/v2.0/authorize`: the page for the `login_hint`. For [`STAY`] it waits for the person. For
//!   [`FEDERATED`] it goes to the identity provider's host [`IDP_HOST`] on the same port, off the bound of the
//!   made-up Entra until the user adds the host. For any
//!   other account it sends its sign-in form at once, with `locked=1` only when the page script took web sockets and
//!   WebRTC away from the page. Each page also loads a picture from [`FakeEntra::decoy_port`],
//!   a loopback port off the bound, which counts the connections that reach it.
//! - `GET /adfs/ls/` on [`IDP_HOST`]: the identity provider's page, which sends the sign-in form of its `state` to the
//!   made-up Entra's `/login` at once, as an identity provider sends its answer back to Entra. The test bound reaches
//!   [`IDP_HOST`] on `127.0.0.1`.
//! - `POST /login`: the sign-in form, refused without `locked=1`. It redirects to the request's redirect URI with a new code and the state.
//! - `POST /oauth2/v2.0/token`: the code (its PKCE verifier checked against the authorize request's challenge) or the
//!   refresh token, for made-up tokens and an unsigned ID token that names the account. It refuses each code of
//!   [`TOKEN_REFUSED`].
//! - `POST /api/authsvc/v1.0/authz`: a made-up skypetoken and a region on this origin.
//! - `/api/chatsvc/…`: after [`FakeEntra::chat_through`], the requests go on to a mock chat service (`teams-mock`, plain
//!   HTTP on loopback), and [`MS_USER`] is an account of the mock's world. Else 404. While
//!   [`FakeEntra::chat_service_answers`] is off, each of these requests gets a 503.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::{Form, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ngteams_server::config::TlsConfig;
use ngteams_server::serve::Listener;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// The account that signs in at once.
pub const MS_USER: &str = "morgan@example.test";
/// Its display name.
pub const MS_NAME: &str = "Morgan Example";
/// The account whose page waits for the person (for a close).
pub const STAY: &str = "stay@example.test";
/// The account whose page goes to its identity provider.
pub const FEDERATED: &str = "federated@example.test";
/// The account whose code the token endpoint refuses: a failed token answer.
pub const TOKEN_REFUSED: &str = "refused@example.test";
/// The identity provider's host, off the bound.
pub const IDP_HOST: &str = "idp.example.test";
/// The access token of [`MS_USER`] after [`FakeEntra::chat_through`]: the mock chat service takes it as its account's.
pub const MS_ACCESS_TOKEN: &str = "made-up-access-token-ms";
/// The made-up tenant.
pub const TENANT: &str = "00000000-0000-4000-8000-00000000e171";

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A made-up certificate authority and the leaf it signed for `127.0.0.1`, written into `dir`: the server's files and
/// the CA's PEM file.
pub fn tls_files(dir: &Path) -> TestResult<(TlsConfig, PathBuf)> {
    let ca_key = KeyPair::generate()?;
    let mut ca = CertificateParams::new(Vec::new())?;
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name
        .push(rcgen::DnType::CommonName, "ngteams made-up Entra certificate authority");
    let ca_cert = ca.self_signed(&ca_key)?;
    let key = KeyPair::generate()?;
    let leaf = CertificateParams::new(vec!["127.0.0.1".to_owned(), IDP_HOST.to_owned()])?;
    let cert = leaf.signed_by(&key, &Issuer::new(ca, ca_key))?;
    let tls = TlsConfig {
        cert: dir.join("entra-cert.pem"),
        key: dir.join("entra-key.pem"),
    };
    std::fs::write(&tls.cert, cert.pem())?;
    std::fs::write(&tls.key, key.serialize_pem())?;
    let ca_file = dir.join("entra-ca.pem");
    std::fs::write(&ca_file, ca_cert.pem())?;
    Ok((tls, ca_file))
}

/// An authorize request that waits for its form.
#[derive(Clone, Debug)]
struct Asked {
    upn: String,
    challenge: String,
    redirect_uri: String,
}

#[derive(Default)]
struct Books {
    /// By state.
    asked: HashMap<String, Asked>,
    /// By code.
    codes: HashMap<String, Asked>,
    issued: usize,
}

/// The mock chat service behind the made-up Entra, and the object id that [`MS_USER`] has there.
#[derive(Clone)]
struct Upstream {
    origin: String,
    oid: String,
}

struct Entra {
    origin: String,
    decoy_port: u16,
    books: Mutex<Books>,
    upstream: Mutex<Option<Upstream>>,
    chats_down: AtomicBool,
    client: reqwest::Client,
}

impl Entra {
    fn books(&self) -> std::sync::MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `https://idp.example.test:<port>`: the identity provider on the made-up Entra's port.
    fn idp_origin(&self) -> String {
        self.origin.replace("127.0.0.1", IDP_HOST)
    }

    fn upstream(&self) -> Option<Upstream> {
        self.upstream.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The object id of a made-up account: one per name, or the mock's for [`MS_USER`] after
    /// [`FakeEntra::chat_through`].
    fn object_id(&self, upn: &str) -> String {
        match self.upstream() {
            Some(upstream) if upn == MS_USER => upstream.oid,
            _ => object_id(upn),
        }
    }
}

/// A running made-up Entra; stopped when dropped.
pub struct FakeEntra {
    /// `https://127.0.0.1:<port>`.
    pub origin: String,
    /// The certificate authority that signed its certificate (PEM).
    pub ca_file: PathBuf,
    /// Its own certificate (PEM).
    pub cert_file: PathBuf,
    /// The port off the bound that each page asks for a picture.
    pub decoy_port: u16,
    decoys: Arc<AtomicUsize>,
    entra: Arc<Entra>,
    runtime: Option<tokio::runtime::Runtime>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    _dir: tempfile::TempDir,
}

impl FakeEntra {
    /// Starts it on a runtime of its own.
    pub fn start() -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let (tls, ca_file) = tls_files(dir.path())?;
        let cert_file = tls.cert.clone();
        let decoy = TcpListener::bind(("127.0.0.1", 0))?;
        let decoy_port = decoy.local_addr()?.port();
        let decoys = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&decoys);
        std::thread::spawn(move || {
            for stream in decoy.incoming() {
                counted.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let (origin, entra) = runtime.block_on(async {
            let listener = Listener::bind(([127, 0, 0, 1], 0).into())?;
            let origin = format!("https://127.0.0.1:{}", listener.local_addr()?.port());
            let entra = Arc::new(Entra {
                origin: origin.clone(),
                decoy_port,
                books: Mutex::new(Books::default()),
                upstream: Mutex::new(None),
                chats_down: AtomicBool::new(false),
                client,
            });
            tokio::spawn(listener.serve(router(Arc::clone(&entra)), Some(tls), async move {
                let _ = stopped.await;
            }));
            TestResult::Ok((origin, entra))
        })?;
        Ok(Self {
            origin,
            ca_file,
            cert_file,
            decoy_port,
            decoys,
            entra,
            runtime: Some(runtime),
            stop: Some(stop),
            _dir: dir,
        })
    }

    /// How many connections reached the decoy port.
    pub fn decoy_hits(&self) -> usize {
        self.decoys.load(Ordering::SeqCst)
    }

    /// Whether the chat service answers: when `false`, each request of it gets a 503, as a chat service that is down.
    pub fn chat_service_answers(&self, answers: bool) {
        self.entra.chats_down.store(!answers, Ordering::SeqCst);
    }

    /// From now on [`MS_USER`] is the account `oid` of the mock chat service at `origin` (`http://127.0.0.1:<port>`),
    /// with the access token [`MS_ACCESS_TOKEN`], and authz names this origin's chat service, which sends each request
    /// on to the mock's. The caller gives the mock's account that token.
    pub fn chat_through(&self, origin: &str, oid: &str) {
        *self.entra.upstream.lock().unwrap_or_else(PoisonError::into_inner) = Some(Upstream {
            origin: origin.trim_end_matches('/').to_owned(),
            oid: oid.to_owned(),
        });
    }

    /// The certificate authority's PEM.
    pub fn ca_pem(&self) -> TestResult<String> {
        Ok(std::fs::read_to_string(&self.ca_file)?)
    }
}

impl Drop for FakeEntra {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(std::time::Duration::from_secs(5));
        }
    }
}

fn router(entra: Arc<Entra>) -> Router {
    Router::new()
        .route("/oauth2/v2.0/authorize", get(authorize))
        .route("/adfs/ls/", get(identity_provider))
        .route("/login", post(login))
        .route("/oauth2/v2.0/token", post(token))
        .route("/api/authsvc/v1.0/authz", post(authz))
        .fallback(chat_service)
        .with_state(entra)
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn authorize(State(entra): State<Arc<Entra>>, Query(query): Query<HashMap<String, String>>) -> Response {
    let field = |name: &str| query.get(name).cloned().unwrap_or_default();
    let (state, upn) = (field("state"), field("login_hint"));
    if state.is_empty() || field("code_challenge_method") != "S256" {
        return (StatusCode::BAD_REQUEST, "made-up Entra: no state or no S256 challenge").into_response();
    }
    entra.books().asked.insert(
        state.clone(),
        Asked {
            upn: upn.clone(),
            challenge: field("code_challenge"),
            redirect_uri: field("redirect_uri"),
        },
    );
    let decoy = format!(
        "<img alt=\"\" width=\"1\" height=\"1\" src=\"https://127.0.0.1:{}/pixel.gif\">",
        entra.decoy_port
    );
    let action = match upn.as_str() {
        STAY => String::new(),
        FEDERATED => format!(
            "<script>setTimeout(function () {{ location.href = '{}/adfs/ls/?made-up=1&state={}'; }}, 300);</script>",
            entra.idp_origin(),
            escaped(&state)
        ),
        _ => SEND_FORM.to_owned(),
    };
    sign_in_page(&upn, &state, &decoy, "/login", &action)
}

/// Sends the form at once, with `locked=1` only when the page script took web sockets and WebRTC away from the page.
const SEND_FORM: &str = "<script>setTimeout(function () { \
     if (typeof WebSocket === 'undefined' && typeof RTCPeerConnection === 'undefined') { \
     document.getElementById('locked').value = '1'; } \
     document.getElementById('form').submit(); }, 300);</script>";

fn sign_in_page(upn: &str, state: &str, extra: &str, login: &str, action: &str) -> Response {
    Html(format!(
        "<!doctype html><html><head><meta name=\"viewport\" content=\"width=device-width\">\
         <title>Made-up sign-in</title></head><body><h1>Made-up sign-in</h1>\
         <p id=\"who\">{}</p>{extra}\
         <form id=\"form\" method=\"post\" action=\"{}\"><input type=\"hidden\" name=\"state\" value=\"{}\">\
         <input type=\"hidden\" id=\"locked\" name=\"locked\" value=\"0\">\
         <button id=\"next\" type=\"submit\">Next</button></form>{action}</body></html>",
        escaped(upn),
        escaped(login),
        escaped(state)
    ))
    .into_response()
}

/// The identity provider's page on [`IDP_HOST`]: it sends the form of its sign-in back to the made-up Entra.
async fn identity_provider(
    State(entra): State<Arc<Entra>>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    // HTTP/2 names the host in the URI's authority, HTTP/1.1 in the Host header
    let host = uri
        .host()
        .map(str::to_owned)
        .or_else(|| {
            headers
                .get(header::HOST)
                .and_then(|host| host.to_str().ok())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    if host.split(':').next() != Some(IDP_HOST) {
        return (
            StatusCode::NOT_FOUND,
            "made-up Entra: the identity provider answers only on its host",
        )
            .into_response();
    }
    let state = query.get("state").cloned().unwrap_or_default();
    let Some(upn) = entra.books().asked.get(&state).map(|asked| asked.upn.clone()) else {
        return (StatusCode::BAD_REQUEST, "made-up Entra: no such state").into_response();
    };
    sign_in_page(&upn, &state, "", &format!("{}/login", entra.origin), SEND_FORM)
}

async fn login(State(entra): State<Arc<Entra>>, Form(form): Form<HashMap<String, String>>) -> Response {
    if form.get("locked").map(String::as_str) != Some("1") {
        return (StatusCode::BAD_REQUEST, "made-up Entra: the page script did not run").into_response();
    }
    let state = form.get("state").cloned().unwrap_or_default();
    let mut books = entra.books();
    let Some(asked) = books.asked.remove(&state) else {
        return (StatusCode::BAD_REQUEST, "made-up Entra: no such state").into_response();
    };
    books.issued += 1;
    let code = format!("made-up-code-{}", books.issued);
    let location = format!("{}?code={code}&state={state}", asked.redirect_uri);
    books.codes.insert(code, asked);
    (StatusCode::FOUND, [(header::LOCATION, location)]).into_response()
}

/// The object id of a made-up account: one per name.
fn object_id(upn: &str) -> String {
    let digest = Sha256::digest(upn.as_bytes());
    let hex = digest.iter().take(6).fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    format!("00000000-0000-4000-8000-{hex}")
}

fn id_token(entra: &Entra, upn: &str) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256","kid":"made-up"}"#);
    let name = if upn == MS_USER { MS_NAME } else { "Made-up Person" };
    let claims = json!({
        "aud": teams_auth::token::TEAMS_NATIVE_CLIENT_ID,
        "oid": entra.object_id(upn),
        "tid": TENANT,
        "preferred_username": upn,
        "name": name,
    });
    format!(
        "{header}.{}.bWFkZS11cC1zaWduYXR1cmU",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

fn tokens(entra: &Entra, upn: &str, issued: usize) -> Value {
    let access = if upn == MS_USER && entra.upstream().is_some() {
        MS_ACCESS_TOKEN.to_owned()
    } else {
        format!("made-up-access-token-{issued}")
    };
    json!({
        "token_type": "Bearer",
        "scope": "https://api.spaces.skype.com/.default openid profile offline_access",
        "expires_in": 3600,
        "access_token": access,
        "refresh_token": format!("made-up-refresh-token-{}", object_id(upn)),
        "id_token": id_token(entra, upn),
    })
}

fn refused(error: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        axum::Json(json!({"error": error, "error_codes": [9_002_313]})),
    )
        .into_response()
}

async fn token(State(entra): State<Arc<Entra>>, Form(form): Form<HashMap<String, String>>) -> Response {
    let field = |name: &str| form.get(name).cloned().unwrap_or_default();
    let mut books = entra.books();
    books.issued += 1;
    let issued = books.issued;
    match field("grant_type").as_str() {
        "authorization_code" => {
            let Some(asked) = books.codes.remove(&field("code")) else {
                return refused("invalid_grant");
            };
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(field("code_verifier").as_bytes()));
            if challenge != asked.challenge || field("redirect_uri") != asked.redirect_uri || asked.upn == TOKEN_REFUSED
            {
                return refused("invalid_grant");
            }
            axum::Json(tokens(&entra, &asked.upn, issued)).into_response()
        }
        "refresh_token" => {
            let refresh = field("refresh_token");
            let upn = [MS_USER, STAY, FEDERATED]
                .into_iter()
                .find(|upn| refresh == format!("made-up-refresh-token-{}", object_id(upn)));
            match upn {
                Some(upn) => axum::Json(tokens(&entra, upn, issued)).into_response(),
                None => refused("invalid_grant"),
            }
        }
        _ => refused("unsupported_grant_type"),
    }
}

async fn authz(State(entra): State<Arc<Entra>>) -> Response {
    let origin = &entra.origin;
    // the mock's chat service answers on its region's path
    let region = if entra.upstream().is_some() { "amer" } else { "madeup" };
    axum::Json(json!({
        "tokens": {
            "skypeToken": "made-up-skypetoken-0123456789",
            "expiresIn": 86_399,
            "tokenType": "SkypeToken",
        },
        "region": "madeup",
        "partition": "madeup01",
        "regionGtms": {
            "authService": format!("{origin}/api/authsvc"),
            "chatServiceAfd": format!("{origin}/api/chatsvc/{region}"),
        },
        "regionSettings": {},
        "licenseDetails": {"isTeamsEnabled": true},
        "isMultiGeo": false,
    }))
    .into_response()
}

/// A request of the chat service, sent on to the mock's after [`FakeEntra::chat_through`]; 404 for anything else.
async fn chat_service(State(entra): State<Arc<Entra>>, request: axum::extract::Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", axum::http::uri::PathAndQuery::as_str);
    let Some(upstream) = entra.upstream().filter(|_| path.starts_with("/api/chatsvc/")) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if entra.chats_down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Ok(body) = axum::body::to_bytes(body, 16 << 20).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut sent = entra
        .client
        .request(parts.method, format!("{}{path}", upstream.origin))
        .body(body);
    for (name, value) in &parts.headers {
        if name != header::HOST && name != header::CONTENT_LENGTH {
            sent = sent.header(name, value);
        }
    }
    let Ok(answer) = sent.send().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let status = answer.status();
    let headers = answer.headers().clone();
    let Ok(bytes) = answer.bytes().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let mut response = (status, bytes).into_response();
    for (name, value) in &headers {
        if name != header::CONTENT_LENGTH && name != header::TRANSFER_ENCODING {
            response.headers_mut().insert(name, value.clone());
        }
    }
    response
}
