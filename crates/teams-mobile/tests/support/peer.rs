//! Another user's client on an own server: an engine of `teams-core` with its tokens in memory. The tests of the
//! facade and the emulator e2e harness (`examples/android_e2e_harness.rs`) both use it.

use super::own_server::{OwnServer, PASSWORD};
use teams_app::accounts::{self, AccountFiles, PersonalPaths};
use teams_app::signin;
use teams_auth::authz::Region;
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_core::engine::{Action, EngineRequests};
use teams_core::{CallFloor, Transient, account};
use teams_proto::Mri;
use teams_proto::chat::MessageText;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Peer {
    requests: EngineRequests,
    engine: Option<account::AccountEngine<MemorySecretStore>>,
    runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl Peer {
    /// Signs in as `upn`, a user of `server` with the password [`PASSWORD`], and starts its engine.
    pub fn start(server: &OwnServer, upn: &str, display_name: &str) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let files = AccountFiles::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data")));
        let own = accounts::OwnServer::parse(&server.origin, &server.ca_file.display().to_string())?;
        let store = MemorySecretStore::new();
        let account =
            signin::runtime()?.block_on(signin::add_own(&files, upn, &own, &Secret::new(PASSWORD), &store))?;
        let region_file = files.paths.region_file(&account).ok_or("the peer's region file")?;
        let parts = account::Account {
            upn: account.id(),
            mri: account.mri().ok_or("the peer's MRI")?.as_str().to_owned(),
            display_name: display_name.to_owned(),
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
    pub fn chat_with(&self, other: &str) -> Result<String> {
        let created = futures_executor::block_on(self.requests.write(Action::CreateChat {
            others: vec![Mri::new(format!("8:orgid:{other}"))],
            topic: None,
        }))?;
        Ok(created.message_id.ok_or("the new chat's id")?)
    }

    pub fn send(&self, chat: &str, text: &str) -> Result {
        let sent = futures_executor::block_on(self.requests.write(Action::Send {
            conversation: chat.to_owned(),
            text: MessageText::plain(text)?,
        }))?;
        sent.message_id.ok_or("the server took no message")?;
        Ok(())
    }

    pub fn types(&self, chat: &str) -> Result {
        futures_executor::block_on(self.requests.transient(Transient::Typing {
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
