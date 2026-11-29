//! The facade as the phone app drives it, end to end against in-process own servers: the first start, the password
//! that must change, two accounts on two servers that get what a peer sends, a restart over the same files, a sign-in
//! again, a removal, and sealed tokens that are damaged. The peer is an engine of `teams-core` on the same server, as
//! another user's client. Made-up users only; nothing leaves loopback.

#[expect(dead_code, reason = "this binary does not ask for a setup code")]
mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use support::own_server::{OwnServer, PASSWORD};
use support::{TestResult, Xor, block_on, config, within, xor_platform};
use teams_app::accounts::{self, AccountFiles, PersonalAccount, PersonalPaths};
use teams_app::admin::{AdminProblem, SAME_PASSWORD};
use teams_app::signin;
use teams_auth::authz::Region;
use teams_auth::refresh::refresh_token_key;
use teams_auth::secrets::sealed::{SealedFileStore, Sealer};
use teams_auth::secrets::{MemorySecretStore, Secret, SecretError, SecretStore};
use teams_core::engine::{Action, EngineRequests};
use teams_core::{CallFloor, Transient, account};
use teams_mobile::{
    AccountInfo, AccountSession, Change, ConnectionState, Mobile, MobileError, OwnServerForm, OwnSignInEnd, Platform,
};
use teams_proto::Mri;
use teams_proto::chat::MessageText;

const ONE: &str = "one@example.test";
const TWO: &str = "two@example.test";
const PEER: &str = "peer@example.test";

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
    signed(block_on(mobile.own_sign_in(
        None,
        form(server),
        user.to_owned(),
        PASSWORD.to_owned(),
    ))?)
}

/// Pulls until `wanted` takes a change, within a minute. Every batch holds each change (but typing) once; the changes
/// pulled come back in order.
fn pull_until(session: &AccountSession, wanted: impl Fn(&Change) -> bool) -> TestResult<Vec<Change>> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        let batch = within(session.next_events(64))??;
        assert!(!batch.is_empty());
        for (at, change) in batch.iter().enumerate() {
            if !matches!(change, Change::Typing { .. }) {
                assert!(
                    !batch[..at].contains(change),
                    "twice in one batch: {change:?} in {batch:?}"
                );
            }
        }
        let found = batch.iter().any(&wanted);
        seen.extend(batch);
        if found {
            return Ok(seen);
        }
    }
    Err(format!("the change did not come; pulled {seen:?}").into())
}

fn connected(session: &AccountSession) -> TestResult<Vec<Change>> {
    pull_until(session, |change| {
        *change
            == Change::Connection {
                state: ConnectionState::Connected,
            }
    })
}

fn messages_in(chat: &str) -> impl Fn(&Change) -> bool + '_ {
    move |change| matches!(change, Change::Messages { conversation } if conversation == chat)
}

fn mentions(changes: &[Change], chat: &str) -> bool {
    changes.iter().any(|change| match change {
        Change::Messages { conversation }
        | Change::Conversation { id: conversation }
        | Change::Typing { conversation, .. } => conversation == chat,
        _ => false,
    })
}

/// The [`Xor`] key as the sealed store's sealer: the test reads the facade's secrets as the facade does.
struct XorSealer;

impl Sealer for XorSealer {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, SecretError> {
        Xor.seal(plain.to_vec()).map_err(|_| SecretError::Sealer("xor"))
    }

    fn open(&self, sealed: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>, SecretError> {
        self.seal(sealed).map(zeroize::Zeroizing::new)
    }
}

/// Pulls until the session stopped.
fn pull_until_stopped(session: &AccountSession) -> TestResult {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        match within(session.next_events(64))? {
            Ok(_) => {}
            Err(MobileError::Stopped) => return Ok(()),
            Err(other) => return Err(format!("not stopped: {other}").into()),
        }
    }
    Err("the session did not stop".into())
}

/// Another user's client on an own server: an engine of `teams-core` with its tokens in memory.
struct Peer {
    requests: EngineRequests,
    engine: Option<account::AccountEngine<MemorySecretStore>>,
    runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl Peer {
    fn start(server: &OwnServer) -> TestResult<Self> {
        let dir = tempfile::tempdir()?;
        let files = AccountFiles::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data")));
        let own = accounts::OwnServer::parse(&server.origin, &server.ca_file.display().to_string())?;
        let store = MemorySecretStore::new();
        let account =
            signin::runtime()?.block_on(signin::add_own(&files, PEER, &own, &Secret::new(PASSWORD), &store))?;
        let region_file = files.paths.region_file(&account).ok_or("the peer's region file")?;
        let parts = account::Account {
            upn: account.id(),
            mri: account.mri().ok_or("the peer's MRI")?.as_str().to_owned(),
            display_name: "Peer Example".to_owned(),
            store_file: files.paths.store_file(&account).ok_or("the peer's store file")?,
            region: Region::load(&region_file)?,
            secrets: store,
            push: true,
            known_names: Vec::new(),
            calls: None,
            read_only: false,
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let engine = {
            let _context = runtime.enter();
            account::start_for_cloud(parts, CallFloor::new(), &account.cloud()?)?
        };
        Ok(Self {
            requests: engine.handle.requests(),
            engine: Some(engine),
            runtime,
            _dir: dir,
        })
    }

    /// A new 1:1 chat with the user of object id `other`; its id.
    fn chat_with(&self, other: &str) -> TestResult<String> {
        let created = block_on(self.requests.write(Action::CreateChat {
            others: vec![Mri::new(format!("8:orgid:{other}"))],
            topic: None,
        }))?;
        Ok(created.message_id.ok_or("the new chat's id")?)
    }

    fn send(&self, chat: &str, text: &str) -> TestResult {
        let sent = block_on(self.requests.write(Action::Send {
            conversation: chat.to_owned(),
            text: MessageText::plain(text)?,
        }))?;
        assert!(sent.message_id.is_some(), "{sent:?}");
        Ok(())
    }

    fn types(&self, chat: &str) -> TestResult {
        block_on(self.requests.transient(Transient::Typing {
            conversation: chat.to_owned(),
        }))?;
        Ok(())
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(engine) = self.engine.take() {
            let _context = self.runtime.enter();
            engine.handle.shutdown();
        }
    }
}

/// A server with an administrator, `users` and the peer; the users' object ids.
fn server_with(users: &[&str]) -> TestResult<(OwnServer, Vec<String>)> {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(PEER, "Peer Example")?;
    let ids = users
        .iter()
        .map(|user| server.add_user(user, user))
        .collect::<TestResult<_>>()?;
    Ok((server, ids))
}

#[test]
fn a_first_start_has_no_accounts_and_names_none() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    assert!(block_on(mobile.accounts())?.is_empty());
    assert_eq!(
        block_on(mobile.account(ONE.to_owned())).err(),
        Some(MobileError::NotFound)
    );
    assert_eq!(block_on(mobile.remove(ONE.to_owned())), Err(MobileError::NotFound));
    Ok(())
}

#[test]
fn a_new_password_that_is_the_same_or_too_short_is_refused_and_the_form_stays() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user_to_change(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let change = |new: &str| {
        block_on(mobile.own_change_password(None, form(&server), ONE.to_owned(), PASSWORD.to_owned(), new.to_owned()))
    };

    let same = change(PASSWORD)?;
    assert_eq!(
        same,
        OwnSignInEnd::Failed {
            reason: SAME_PASSWORD.to_owned()
        }
    );
    let short = change("short")?;
    assert_eq!(
        short,
        OwnSignInEnd::Failed {
            reason: AdminProblem::WeakPassword.words()
        }
    );
    assert!(block_on(mobile.accounts())?.is_empty());
    let asked = block_on(mobile.own_sign_in(None, form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    assert_eq!(asked, OwnSignInEnd::MustChangePassword);
    assert_eq!(signed(change("a new password of some length")?)?.upn, ONE);
    Ok(())
}

/// The facade's two accounts on two servers, each with its peer and their 1:1 chat.
struct TwoServers {
    servers: [OwnServer; 2],
    peers: [Peer; 2],
    chats: [String; 2],
}

fn two_servers() -> TestResult<TwoServers> {
    let (first, one) = server_with(&[ONE])?;
    let (second, two) = server_with(&[TWO])?;
    let peers = [Peer::start(&first)?, Peer::start(&second)?];
    let chats = [peers[0].chat_with(&one[0])?, peers[1].chat_with(&two[0])?];
    Ok(TwoServers {
        servers: [first, second],
        peers,
        chats,
    })
}

#[test]
fn two_accounts_on_two_servers_each_get_what_their_peer_sends_and_one_goes() -> TestResult {
    let two_servers = two_servers()?;
    let TwoServers { servers, peers, chats } = &two_servers;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &servers[0], ONE)?;
    let two = sign_in(&mobile, &servers[1], TWO)?;
    assert_ne!(one.id, two.id);
    let sessions = [
        block_on(mobile.account(one.id.clone()))?,
        block_on(mobile.account(two.id.clone()))?,
    ];
    for session in &sessions {
        connected(session)?;
    }

    peers[0].send(&chats[0], "hello one")?;
    peers[1].send(&chats[1], "hello two")?;
    for (at, session) in sessions.iter().enumerate() {
        let pulled = pull_until(session, messages_in(&chats[at]))?;
        assert!(
            !mentions(&pulled, &chats[1 - at]),
            "the other account's chat: {pulled:?}"
        );
    }
    for (at, peer) in peers.iter().enumerate() {
        peer.types(&chats[at])?;
        let pulled = pull_until(
            &sessions[at],
            |change| matches!(change, Change::Typing { conversation, on: true, .. } if *conversation == chats[at]),
        )?;
        assert!(
            !mentions(&pulled, &chats[1 - at]),
            "the other account's chat: {pulled:?}"
        );
    }

    let secrets = SealedFileStore::new(dir.path().join("files/secrets"), "ngteams", Arc::new(XorSealer))?;
    assert!(block_on(secrets.get(&refresh_token_key(&one.id)))?.is_some());
    let store = store_of(dir.path(), &one.id)?;
    assert!(store.is_file());
    eprintln!("the store of the account to remove: {}", store.display());
    block_on(mobile.remove(one.id.clone()))?;
    pull_until_stopped(&sessions[0])?;
    assert!(block_on(secrets.get(&refresh_token_key(&one.id)))?.is_none());
    assert!(block_on(secrets.get(&refresh_token_key(&two.id)))?.is_some());
    for suffix in ["", "-wal", "-shm"] {
        let mut file = store.clone().into_os_string();
        file.push(suffix);
        assert!(!Path::new(&file).exists(), "{}", file.display());
    }

    peers[1].send(&chats[1], "still here")?;
    pull_until(&sessions[1], messages_in(&chats[1]))?;
    assert_eq!(block_on(mobile.accounts())?, vec![AccountInfo { running: true, ..two }]);
    Ok(())
}

/// Waits until no engine holds the lock of `store`: a dropped facade does not wait for its engines to stop.
fn engine_stopped(store: &Path) -> TestResult {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match teams_store::EngineLock::hold(store) {
            Ok(_) => return Ok(()),
            Err(teams_store::StoreError::EngineRunning { .. }) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// The store file of the facade's account `id`, `<files>/data/store/<oid>.sqlite`.
fn store_of(dir: &Path, id: &str) -> TestResult<PathBuf> {
    let paths = PersonalPaths::new(dir.join("files/config"), dir.join("files/data"));
    let account = PersonalAccount::find(&paths, id)?.ok_or("the account's entry")?;
    Ok(paths.store_file(&account).ok_or("the account's store file")?)
}

#[test]
fn a_restart_over_the_same_files_brings_both_accounts_back_and_a_sign_in_again_keeps_the_pull() -> TestResult {
    let (server, ids) = server_with(&[ONE, TWO])?;
    let peer = Peer::start(&server)?;
    let chat = peer.chat_with(&ids[0])?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;
    let two = sign_in(&mobile, &server, TWO)?;
    for id in [&one.id, &two.id] {
        let session = block_on(mobile.account(id.clone()))?;
        connected(&session)?;
    }
    let stores = [store_of(dir.path(), &one.id)?, store_of(dir.path(), &two.id)?];
    drop(mobile);
    for store in &stores {
        engine_stopped(store)?;
    }

    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let back: Vec<(String, bool, bool)> = block_on(mobile.accounts())?
        .into_iter()
        .map(|account| (account.id, account.signed_in, account.running))
        .collect();
    assert_eq!(back, [(one.id.clone(), true, false), (two.id.clone(), true, false)]);
    let old = block_on(mobile.account(one.id.clone()))?;
    connected(&old)?;
    let second = block_on(mobile.account(two.id.clone()))?;
    connected(&second)?;
    peer.send(&chat, "after the restart")?;
    pull_until(&old, messages_in(&chat))?;

    let again = block_on(mobile.own_sign_in(Some(one.id.clone()), form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    assert_eq!(signed(again)?.id, one.id);
    pull_until_stopped(&old)?;
    let new = block_on(mobile.account(one.id.clone()))?;
    connected(&new)?;
    peer.send(&chat, "after the sign-in again")?;
    pull_until(&new, messages_in(&chat))?;
    Ok(())
}

/// Every sealed file of the facade in `dir`, plain (the [`Xor`] key).
fn sealed_files(dir: &Path) -> TestResult<Vec<(PathBuf, Vec<u8>)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir.join("files/secrets"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "sealed") {
            let plain = Xor.open(std::fs::read(&path)?)?;
            files.push((path, plain));
        }
    }
    Ok(files)
}

/// What the app can show of `error`: its text and its debug form.
fn shown(error: &MobileError) -> String {
    format!("{error} {error:?}")
}

/// Signs `ONE` in on a facade in `dir`, then damages each sealed file with `damage`, if any; the secrets that were
/// there.
fn signed_in_then_damaged(
    server: &OwnServer,
    dir: &tempfile::TempDir,
    damage: Option<&[u8]>,
) -> TestResult<Vec<String>> {
    let mobile = Mobile::open(&config(dir, xor_platform()))?;
    sign_in(&mobile, server, ONE)?;
    drop(mobile);
    let mut secrets = Vec::new();
    for (path, plain) in sealed_files(dir.path())? {
        secrets.push(String::from_utf8(plain)?);
        if let Some(damage) = damage {
            std::fs::write(&path, damage)?;
        }
    }
    assert!(!secrets.is_empty());
    Ok(secrets)
}

/// Starts the account `ONE` after `damage` replaced its sealed files: a signed-out error that shows no token, or a
/// session that tells it signed out.
fn a_damaged_sealed_token_file(damage: &[u8]) -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let secrets = signed_in_then_damaged(&server, &dir, Some(damage))?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let id = block_on(mobile.accounts())?.first().ok_or("the account")?.id.clone();
    match block_on(mobile.account(id)) {
        Err(error) => {
            eprintln!("damage {damage:?}: {error:?}");
            assert_eq!(error, MobileError::SignedOut);
            let text = shown(&error);
            assert!(secrets.iter().all(|secret| !text.contains(secret.as_str())), "{text}");
        }
        Ok(session) => {
            let pulled = pull_until(&session, |change| *change == Change::SignedOut)?;
            eprintln!("damage {damage:?}: started, then {pulled:?}");
        }
    }
    Ok(())
}

#[test]
fn a_sealed_token_file_that_opens_to_no_text_signs_the_account_out() -> TestResult {
    a_damaged_sealed_token_file(b"\xa5\xa5\xa5")
}

#[test]
fn an_empty_sealed_token_file_signs_the_account_out() -> TestResult {
    a_damaged_sealed_token_file(b"")
}

#[test]
fn a_sealed_token_file_that_holds_no_token_signs_the_account_out() -> TestResult {
    a_damaged_sealed_token_file(&Xor.seal(b"not a token".to_vec())?)
}

/// A platform that refuses to seal or open, with the words a Keystore error can carry.
struct Refuses;

impl Platform for Refuses {
    fn seal(&self, _: Vec<u8>) -> Result<Vec<u8>, teams_mobile::PlatformError> {
        Err(teams_mobile::PlatformError::Key {
            reason: "KeyPermanentlyInvalidatedException".to_owned(),
        })
    }

    fn open(&self, sealed: Vec<u8>) -> Result<Vec<u8>, teams_mobile::PlatformError> {
        self.seal(sealed)
    }
}

#[test]
fn a_platform_that_refuses_gives_a_clear_end_and_shows_no_secret() -> TestResult {
    let server = OwnServer::start()?;
    server.add_admin()?;
    server.add_user(ONE, "One Example")?;
    let dir = tempfile::tempdir()?;
    let refused = Mobile::open(&config(&dir, Arc::new(Refuses)))?;
    let ended = block_on(refused.own_sign_in(None, form(&server), ONE.to_owned(), PASSWORD.to_owned()))?;
    let OwnSignInEnd::Failed { reason } = &ended else {
        return Err(format!("not refused: {ended:?}").into());
    };
    eprintln!("a new sign-in with a key that refuses: {reason}");
    assert!(!reason.is_empty() && !reason.contains(PASSWORD), "{reason}");
    assert!(block_on(refused.accounts())?.iter().all(|account| !account.signed_in));
    drop(refused);

    let secrets = signed_in_then_damaged(&server, &dir, None)?;
    let refused = Mobile::open(&config(&dir, Arc::new(Refuses)))?;
    let id = block_on(refused.accounts())?.first().ok_or("the account")?.id.clone();
    let error = block_on(refused.account(id))
        .err()
        .ok_or("an account started over a key that refuses")?;
    eprintln!("a start with a key that refuses: {error:?}");
    let text = shown(&error);
    assert!(secrets.iter().all(|secret| !text.contains(secret.as_str())), "{text}");
    Ok(())
}

/// Every path under `dir` whose name holds `oid`, and every path below such a directory.
fn paths_naming(dir: &Path, oid: &str) -> TestResult<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut open = vec![(dir.to_path_buf(), false)];
    while let Some((at, named_above)) = open.pop() {
        for entry in std::fs::read_dir(&at)? {
            let path = entry?.path();
            let named = named_above
                || path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(oid));
            if named {
                found.push(path.clone());
            }
            if path.is_dir() {
                open.push((path, named));
            }
        }
    }
    found.sort();
    Ok(found)
}

#[test]
fn a_removed_account_keeps_no_data_file_and_a_new_sign_in_starts_it_again() -> TestResult {
    let (server, ids) = server_with(&[ONE])?;
    let peer = Peer::start(&server)?;
    let chat = peer.chat_with(&ids[0])?;
    let dir = tempfile::tempdir()?;
    let mobile = Mobile::open(&config(&dir, xor_platform()))?;
    let one = sign_in(&mobile, &server, ONE)?;
    let session = block_on(mobile.account(one.id.clone()))?;
    connected(&session)?;
    peer.send(&chat, "before the removal")?;
    pull_until(&session, messages_in(&chat))?;
    let store = store_of(dir.path(), &one.id)?;
    let oid = store
        .file_stem()
        .ok_or("the store's name")?
        .to_string_lossy()
        .into_owned();
    let files = dir.path().join("files");
    eprintln!("before the removal: {:?}", paths_naming(&files, &oid)?);

    block_on(mobile.remove(one.id.clone()))?;
    pull_until_stopped(&session)?;
    let left = paths_naming(&files, &oid)?;
    eprintln!("after the removal: {left:?}");
    let runs = PathBuf::from(format!("{}-runs", store.display()));
    let data: Vec<_> = left.iter().filter(|path| !path.starts_with(&runs)).collect();
    assert!(data.is_empty(), "{data:?}");
    assert!(
        left.iter()
            .all(|path| path.is_dir() || path.extension().is_some_and(|extension| extension == "lock")),
        "{left:?}"
    );
    assert!(sealed_files(dir.path())?.is_empty());
    assert!(block_on(mobile.accounts())?.is_empty());
    assert_eq!(
        block_on(mobile.account(one.id.clone())).err(),
        Some(MobileError::NotFound)
    );

    let again = sign_in(&mobile, &server, ONE)?;
    let session = block_on(mobile.account(again.id.clone()))?;
    // the first catch-up into the new store brings back the message from before the removal
    if !connected(&session)?.contains(&Change::Conversations) {
        pull_until(&session, |change| *change == Change::Conversations)?;
    }
    assert!(store_of(dir.path(), &again.id)?.is_file());
    peer.send(&chat, "after the new sign-in")?;
    pull_until(&session, messages_in(&chat))?;
    Ok(())
}
