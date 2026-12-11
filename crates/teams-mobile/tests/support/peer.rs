//! Another user's client on an own server: an engine of `teams-core` with its tokens in memory. The tests of the
//! facade and the emulator e2e harness (`examples/android_e2e_harness.rs`) both use it.

use super::own_server::{OwnServer, PASSWORD};
use teams_app::accounts::{self, AccountFiles, PersonalPaths};
use teams_app::signin;
use teams_auth::authz::Region;
use teams_auth::secrets::{MemorySecretStore, Secret};
use teams_core::engine::{Action, EngineRequests};
use teams_core::{CallFloor, ChannelDraft, ChatHistory, Transient, account};
use teams_proto::chat::{MessageText, Node, RichText};
use teams_proto::{
    ChannelLayout, Mri, NewChannel, NewChannelKind, NewTeam, PastedFormat, PastedPicture, TeamRole, TeamWrite,
    reply_chain_id, sent_picture,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A made-up picture: a PNG of 96 by 64 pixels in one colour.
pub const PNG: [u8; 162] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x60, 0x00, 0x00, 0x00, 0x40, 0x08, 0x02, 0x00, 0x00, 0x00, 0x6a, 0x56, 0xe5, 0x59, 0x00, 0x00, 0x00, 0x69, 0x49,
    0x44, 0x41, 0x54, 0x78, 0xda, 0xed, 0xd0, 0x31, 0x0d, 0x00, 0x00, 0x08, 0x03, 0xb0, 0xf9, 0xe4, 0x40, 0x2e, 0xb6,
    0x70, 0xc0, 0xcd, 0xd1, 0xa4, 0x0a, 0x9a, 0xea, 0xe1, 0x10, 0x05, 0x82, 0x04, 0x09, 0x12, 0x24, 0x48, 0x90, 0x20,
    0x41, 0x08, 0x12, 0x24, 0x48, 0x90, 0x20, 0x41, 0x82, 0x04, 0x21, 0x48, 0x90, 0x20, 0x41, 0x82, 0x04, 0x09, 0x12,
    0x84, 0x20, 0x41, 0x82, 0x04, 0x09, 0x12, 0x24, 0x48, 0x90, 0x20, 0x04, 0x09, 0x12, 0x24, 0x48, 0x90, 0x20, 0x41,
    0x82, 0x10, 0x24, 0x48, 0x90, 0x20, 0x41, 0x82, 0x04, 0x09, 0x42, 0x90, 0x20, 0x41, 0x82, 0x04, 0x09, 0x12, 0x24,
    0x48, 0x10, 0x82, 0x04, 0x09, 0x12, 0xf4, 0xcf, 0x02, 0x92, 0x6b, 0x1a, 0x1d, 0xdf, 0x6f, 0x6f, 0x42, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
/// The size of [`PNG`].
pub const PNG_SIZE: (u32, u32) = (96, 64);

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

    /// The peer's MRI.
    pub fn mri(&self) -> String {
        self.requests.me().to_owned()
    }

    /// A new 1:1 chat with the user of object id `other`; its id.
    pub fn chat_with(&self, other: &str) -> Result<String> {
        let created = futures_executor::block_on(self.requests.write(Action::CreateChat {
            others: vec![Mri::new(format!("8:orgid:{other}"))],
            topic: None,
        }))?;
        Ok(created.message_id.ok_or("the new chat's id")?)
    }

    /// A new group chat with the users of object ids `others`, named `topic` when one is given; its id.
    pub fn group_with(&self, others: &[&str], topic: Option<&str>) -> Result<String> {
        let created = futures_executor::block_on(
            self.requests.write(Action::CreateChat {
                others: others
                    .iter()
                    .map(|other| Mri::new(format!("8:orgid:{other}")))
                    .collect(),
                topic: topic.map(str::to_owned),
            }),
        )?;
        Ok(created.message_id.ok_or("the new chat's id")?)
    }

    /// Sends `text` as one message; its id.
    pub fn send(&self, chat: &str, text: &str) -> Result<String> {
        self.send_text(chat, MessageText::plain(text)?)
    }

    /// Sends `nodes` as one message.
    pub fn send_rich(&self, chat: &str, nodes: Vec<Node>) -> Result {
        let text = RichText {
            nodes,
            truncated: false,
        };
        self.send_text(chat, MessageText::new(text, [])?)?;
        Ok(())
    }

    /// Uploads [`PNG`] to the chat's media and sends it as a message with `caption` before it.
    pub fn send_picture(&self, chat: &str, caption: &str) -> Result {
        let picture = PastedPicture {
            format: PastedFormat::Png,
            bytes: PNG.to_vec(),
        };
        let object = futures_executor::block_on(self.requests.upload_picture(chat.to_owned(), picture))?;
        let image = sent_picture(&object, PNG_SIZE).ok_or("the uploaded picture's object")?;
        self.send_rich(
            chat,
            vec![Node::Paragraph(vec![
                Node::Text {
                    text: caption.to_owned(),
                    marks: teams_proto::chat::Marks::NONE,
                },
                Node::Image(image),
            ])],
        )
    }

    fn send_text(&self, chat: &str, text: MessageText) -> Result<String> {
        let sent = futures_executor::block_on(self.requests.write(Action::Send {
            conversation: chat.to_owned(),
            text,
        }))?;
        Ok(sent.message_id.ok_or("the server took no message")?)
    }

    /// Adds the users of object ids `others` to the group chat `chat`, without its history.
    pub fn add_to(&self, chat: &str, others: &[&str]) -> Result {
        futures_executor::block_on(
            self.requests.write(Action::AddMembers {
                conversation: chat.to_owned(),
                members: others
                    .iter()
                    .map(|other| Mri::new(format!("8:orgid:{other}")))
                    .collect(),
                history: ChatHistory::None,
            }),
        )?;
        Ok(())
    }

    /// A new team named `name`, with its "General" channel, and the users of object ids `others` on it as members; its
    /// thread (the General channel's id) and its group.
    pub fn make_team(&self, name: &str, others: &[&str]) -> Result<(String, String)> {
        let create = TeamWrite::Create(NewTeam {
            name: name.to_owned(),
            description: format!("{name}'s made-up people"),
            first_channel: "General".to_owned(),
            public: false,
        });
        let written = futures_executor::block_on(self.requests.team_write(create, None))?;
        let (team, group) = written.created.ok_or("the new team")?;
        let group = group.ok_or("the new team's group")?;
        let add = TeamWrite::AddMembers {
            team: team.clone(),
            group: group.clone(),
            members: others
                .iter()
                .map(|other| (Mri::new(format!("8:orgid:{other}")), TeamRole::Member))
                .collect(),
        };
        futures_executor::block_on(self.requests.team_write(add, None))?;
        Ok((team, group))
    }

    /// A new standard channel named `name` in the team `team` of group `group`, shown to everyone; its thread.
    pub fn make_channel(&self, team: &str, group: &str, name: &str) -> Result<String> {
        Ok(self.new_channel(team, group, name, NewChannelKind::Standard)?.0)
    }

    /// A new private channel named `name` in the team `team` of group `group`, with `others` (MRIs) in it besides the
    /// peer; its thread.
    pub fn make_private_channel(&self, team: &str, group: &str, name: &str, others: &[&str]) -> Result<String> {
        let (thread, made) = self.new_channel(team, group, name, NewChannelKind::Private)?;
        let channel_group = made.ok_or("the new channel's group")?;
        let members = others.iter().map(|other| (*other).to_owned()).collect();
        let failed = futures_executor::block_on(self.requests.add_channel_members(group, channel_group, members))?;
        if !failed.is_empty() {
            return Err(format!("not added to the channel: {failed:?}").into());
        }
        Ok(thread)
    }

    fn new_channel(
        &self,
        team: &str,
        group: &str,
        name: &str,
        kind: NewChannelKind,
    ) -> Result<(String, Option<String>)> {
        let draft = ChannelDraft {
            channel: NewChannel {
                team: team.to_owned(),
                group: group.to_owned(),
                mailbox: None,
                name: name.to_owned(),
                description: format!("About {name}"),
                kind,
                layout: ChannelLayout::Threads,
            },
            show_by_default: kind == NewChannelKind::Standard,
        };
        let made = futures_executor::block_on(self.requests.create_channel(draft))?;
        Ok((made.thread.ok_or("the new channel's thread")?, made.group))
    }

    /// Sends `text` as a reply to the post `post` of the channel `channel`; its id.
    pub fn reply(&self, channel: &str, post: &str, text: &str) -> Result<String> {
        let chain = reply_chain_id(channel, post).ok_or("the post's reply chain")?;
        self.send(&chain, text)
    }

    /// The engine's requests, for the harness's other actions of the peer.
    pub const fn requests(&self) -> &EngineRequests {
        &self.requests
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
