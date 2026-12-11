//! The account's teams and their channels, as the desktop's Teams list shows them (`teams_ui::teams_list`), read
//! only.
//!
//! - **From the store only** ([`list`]): the engine's stored teams, in the order that the service lists them, each with
//!   its channels (its general one first). The engine reads them from the service in the background when they are
//!   missing or old, and tells a change ([`crate::Change::Teams`]). Before a read settled them the list says so
//!   ([`TeamsState::Loading`]), or, when the last read failed, that the teams cannot be read
//!   ([`TeamsState::Unreadable`]).
//! - **Hidden**: a team that the account hid comes after the others, in [`TeamList::hidden`]; a channel that is not in
//!   the account's channel list is marked ([`ChannelRow::shown`]), and the app shows it only on "See all channels".
//! - **Unread**: each channel's unread count, as a chat's is counted; a team with an unread channel is bold.
//! - **A team's face** ([`TeamRow::initials`], [`TeamRow::colour`]): its initials on its colour, until its picture
//!   ([`crate::AccountSession::team_picture`]) is read.
//! - **A channel** opens as a [`crate::ChatView`] in its place ([`crate::AccountSession::open_channel`]).

use teams_app::chat_text::{team_colour, team_initials};
use teams_core::engine::EngineRequests;
use teams_proto::TeamPicture;
use teams_store::{ChannelKind as StoredKind, Team, TeamChannel};

use crate::error::MobileError;

/// What the list says before the teams were read: the desktop's words.
pub const LOADING: &str = "Loading teams…";
/// What the list says when the account is in no team.
pub const NO_TEAMS: &str = "No teams to show";
/// What the list says when no teams are stored and the last read of them failed.
pub const UNREADABLE: &str = "Teams can't be read right now";

/// Who a channel is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ChannelKind {
    /// Everyone on the team.
    Standard,
    /// Specific people on the team: Teams' lock shows by its name.
    Private,
    /// People or teams that it was shared with.
    Shared,
}

impl ChannelKind {
    pub(crate) const fn of(kind: StoredKind) -> Self {
        match kind {
            StoredKind::Standard => Self::Standard,
            StoredKind::Private => Self::Private,
            StoredKind::Shared => Self::Shared,
        }
    }
}

/// One channel of a team.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChannelRow {
    pub id: String,
    pub name: String,
    pub general: bool,
    pub kind: ChannelKind,
    /// It is in the account's channel list; else it shows only on "See all channels".
    pub shown: bool,
    /// Its messages from others after the account's read horizon.
    pub unread: u64,
}

/// One team, with its channels.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TeamRow {
    /// Its id: its general channel's.
    pub id: String,
    pub name: String,
    /// What its face shows until its picture is read.
    pub initials: String,
    /// Its face's colour, `0xRRGGBB`.
    pub colour: u32,
    /// It has a picture to read ([`crate::AccountSession::team_picture`]).
    pub picture: bool,
    pub archived: bool,
    /// Its channels in the order listed, the general one first.
    pub channels: Vec<ChannelRow>,
    /// How many of its channels are not in the account's channel list.
    pub hidden_channels: u32,
    /// A channel of it has something unread.
    pub unread: bool,
}

/// Where the list stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TeamsState {
    /// No read settled the teams yet.
    Loading,
    /// No teams are stored and the last read of them failed.
    Unreadable,
    /// The account is in no team.
    NoTeams,
    Listed,
}

/// The teams list.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TeamList {
    pub state: TeamsState,
    /// What the list says in place of the teams: `None` while it lists them.
    pub note: Option<String>,
    /// The teams that the account did not hide, in the service's order.
    pub teams: Vec<TeamRow>,
    /// The teams that the account hid.
    pub hidden: Vec<TeamRow>,
}

/// The list from the store (see the module docs); `failed` says that the last read of the teams failed.
pub(crate) async fn list(requests: &EngineRequests, failed: bool) -> Result<TeamList, MobileError> {
    let Some(teams) = requests.teams().await? else {
        let state = if failed {
            TeamsState::Unreadable
        } else {
            TeamsState::Loading
        };
        let note = if failed { UNREADABLE } else { LOADING };
        return Ok(TeamList {
            state,
            note: Some(note.to_owned()),
            teams: Vec::new(),
            hidden: Vec::new(),
        });
    };
    if teams.is_empty() {
        return Ok(TeamList {
            state: TeamsState::NoTeams,
            note: Some(NO_TEAMS.to_owned()),
            teams: Vec::new(),
            hidden: Vec::new(),
        });
    }
    let mut shown = Vec::new();
    let mut hidden = Vec::new();
    for team in &teams {
        let row = row_of(requests, team).await?;
        if team.about.hidden {
            hidden.push(row);
        } else {
            shown.push(row);
        }
    }
    Ok(TeamList {
        state: TeamsState::Listed,
        note: None,
        teams: shown,
        hidden,
    })
}

async fn row_of(requests: &EngineRequests, team: &Team) -> Result<TeamRow, MobileError> {
    let mut channels = Vec::with_capacity(team.channels.len());
    for channel in &team.channels {
        channels.push(channel_row(requests, channel).await?);
    }
    Ok(TeamRow {
        id: team.id.clone(),
        initials: team_initials(&team.name),
        colour: team_colour(&team.name),
        name: team.name.clone(),
        picture: team.group_id.is_some(),
        archived: team.archived,
        unread: channels.iter().any(|channel| channel.unread > 0),
        hidden_channels: u32::try_from(team.hidden_channels()).unwrap_or(u32::MAX),
        channels,
    })
}

async fn channel_row(requests: &EngineRequests, channel: &TeamChannel) -> Result<ChannelRow, MobileError> {
    Ok(ChannelRow {
        id: channel.id.clone(),
        name: channel.name.clone(),
        general: channel.general,
        kind: ChannelKind::of(channel.kind),
        shown: channel.shown,
        unread: requests.unread_count(channel.id.clone()).await?,
    })
}

/// Where a channel is: its team and itself, as the store names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChannelInfo {
    pub(crate) channel: String,
    pub(crate) name: String,
    pub(crate) team: String,
    pub(crate) team_name: String,
    pub(crate) kind: ChannelKind,
}

/// The team and the channel `channel`, when the stored teams have it.
pub(crate) async fn channel_info(requests: &EngineRequests, channel: &str) -> Result<Option<ChannelInfo>, MobileError> {
    let teams = requests.teams().await?.unwrap_or_default();
    Ok(teams.iter().find_map(|team| {
        let found = team.channels.iter().find(|shown| shown.id == channel)?;
        Some(ChannelInfo {
            channel: found.id.clone(),
            name: found.name.clone(),
            team: team.id.clone(),
            team_name: team.name.clone(),
            kind: ChannelKind::of(found.kind),
        })
    }))
}

/// The ask of `team`'s picture, for the account `me`: `None` for a team that has no group, or an account that is not a
/// work account.
pub(crate) async fn picture_ask(requests: &EngineRequests, team: &str) -> Result<Option<TeamPicture>, MobileError> {
    let Some(own) = requests.me().strip_prefix("8:orgid:").map(str::to_owned) else {
        return Ok(None);
    };
    let teams = requests.teams().await?.unwrap_or_default();
    Ok(teams.into_iter().find(|found| found.id == team).and_then(|found| {
        Some(TeamPicture {
            own,
            group: found.group_id?,
            name: found.name,
            etag: found.about.picture_etag.unwrap_or_default(),
        })
    }))
}
