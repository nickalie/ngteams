//! Find in chat's search of one chat or channel (`docs/protocol/search.md#find-in-chat`): the same results path as
//! the title bar's, its one entity request scoped to the conversation by its query, as the web client asks it.
//!
//! - **Messages** ([`SubstrateSearch::in_conversation`]): `clientthreadid:<thread>`, a chat's messages left out of a
//!   channel's search and a channel's out of a chat's by their thread type, the messages deleted on the client left out,
//!   then the words typed. A chat's request is filtered on `conversationType`, a channel's on its team's group.
//! - **The filters** go before the scope, each joined with `AND`: the sent time (`sent >= … AND sent < …`, UTC),
//!   `hasattachment:yes`, and `mentions:<oid>` (the account's object id without its dashes).
//! - **Files** ([`SubstrateSearch::files_in_chat`]): the files shared in a chat, a `File` request whose query names the
//!   chat in an annotation, the newest first; a time filter is on `LastModifiedTime`.

use std::fmt::Write as _;

use serde_json::{Value, json};
use time::OffsetDateTime;

use super::{Path, SubstrateSearch, fresh_id};

/// The fields of a message Find in chat asks for.
const FIND_MESSAGE_FIELDS: [&str; 11] = [
    "Extension_SkypeSpaces_ConversationPost_Extension_FromSkypeInternalId_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_FileData_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_ThreadType_String",
    "GroupId",
    "Extension_SkypeSpaces_ConversationPost_Extension_SenderTenantId_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_ParentMessageId_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_ConversationType_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_Topic_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_ImageSrc_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_ParentMessageId_String",
    "Extension_SkypeSpaces_ConversationPost_Extension_MessageSubType_String",
];

/// The fields of a file Find in chat asks for.
const FIND_FILE_FIELDS: [&str; 20] = [
    "DefaultEncodingUrl",
    "FileName",
    "FileType",
    "HitHighlightedSummary",
    "LastModifiedTime",
    "LinkingUrl",
    "ModifiedBy",
    "OriginalPath",
    "Path",
    "Title",
    "ServerRedirectedPreviewUrl",
    "SpWebUrl",
    "ChannelGroupId",
    "FileExtension",
    "VisualizationAccessURL",
    "LastSharedWithMailboxOwnerByDisplayName",
    "LastSharedWithMailboxOwnerDateTime",
    "FileContextType",
    "ClassicAttachmentVisualizationUrl",
    "UniqueId",
];

/// The thread types of a channel's posts and replies.
const CHANNEL_THREADS: &str = "Extension_SkypeSpaces_ConversationPost_Extension_ThreadType_String:(topic OR space)";

/// Where Find in chat searches.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FindPlace {
    /// A chat: a 1:1, group or meeting chat.
    Chat,
    /// A channel, of the team whose group is `group_id`.
    Channel { group_id: String },
}

/// Find in chat's filters of messages.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct FindFilters {
    /// Sent from the first time up to the second (ms since the epoch, the end left out).
    pub sent: Option<(i64, i64)>,
    /// Only the messages with an attachment.
    pub attachment: bool,
    /// Only the messages that mention the account, by its object id.
    pub mentions: Option<String>,
}

impl FindFilters {
    /// Whether any filter is on.
    #[must_use]
    pub fn any(&self) -> bool {
        self.sent.is_some() || self.attachment || self.mentions.is_some()
    }
}

impl SubstrateSearch {
    /// The messages of `thread` (a chat or a channel, `place`) that hold `query` and pass `filters`, a page from `from`
    /// on.
    #[must_use]
    pub fn in_conversation(query: &str, thread: &str, place: &FindPlace, filters: &FindFilters, from: u32) -> Self {
        let query = query.trim();
        let (threads, filter) = match place {
            FindPlace::Chat => (
                format!("NOT ({CHANNEL_THREADS})"),
                json!({ "term": { "conversationType": "OneToOne" } }),
            ),
            FindPlace::Channel { group_id } => (
                format!("({CHANNEL_THREADS})"),
                json!({ "term": { "groupId": group_id } }),
            ),
        };
        let asked = format!(
            "{}clientthreadid:{thread} AND {threads} AND NOT (isClientSoftDeleted:TRUE) {query}",
            filter_terms(filters)
        );
        let request = json!({
            "entityType": "Message",
            "contentSources": ["Teams"],
            "fields": FIND_MESSAGE_FIELDS,
            "query": { "queryString": asked, "displayQueryString": query },
            "propertySet": "Optimized",
            "from": from,
            "size": super::PAGE,
            "filter": filter,
        });
        Self::contextual(&request, "ContextualTypeahead")
    }

    /// The files shared in chat `thread` whose names or text hold `query` (changed in `sent`, when given), the newest
    /// first, a page from `from` on.
    #[must_use]
    pub fn files_in_chat(query: &str, thread: &str, sent: Option<(i64, i64)>, from: u32) -> Self {
        let query = query.trim();
        let asked = match sent {
            Some((start, end)) => format!(
                "LastModifiedTime >= {} AND LastModifiedTime < {} AND {query}",
                utc(start),
                utc(end)
            ),
            None => query.to_owned(),
        };
        let request = json!({
            "entityType": "File",
            "contentSources": ["OneDriveBusiness"],
            "fields": FIND_FILE_FIELDS,
            "query": {
                "queryString": asked,
                "displayQueryString": query,
                "queryAnnotations": [{ "type": "Chat", "id": thread, "text": "dummyText" }],
            },
            "size": super::PAGE,
            "EnableQueryUnderstanding": false,
            "EnableSpeller": false,
            "HitHighlight": { "HitHighlightedProperties": ["HitHighlightedSummary"], "SummaryLength": 200 },
            "IdFormat": "EwsId",
            "ParserType": "None",
            "propertySet": "Optimized",
            "ResultsMerge": { "Type": "Interleaved" },
            "Sort": [{ "Field": "LastModifiedTime", "SortDirection": "Desc" }],
            "from": from,
        });
        Self::contextual(&request, "ContextualFilesTypeAhead")
    }

    /// A results request of `request` alone, on the contextual search's scenario `query_type`.
    fn contextual(request: &Value, query_type: &str) -> Self {
        let body = json!({
            "entityRequests": [request],
            "cvid": fresh_id(),
            "logicalId": fresh_id(),
            "QueryAlterationOptions": {
                "EnableAlteration": true,
                "EnableSuggestion": true,
                "SupportedRecourseDisplayTypes": ["Suggestion"],
            },
            "scenario": {
                "Dimensions": [
                    { "DimensionName": "QueryType", "DimensionValue": query_type },
                    { "DimensionName": "FormFactor", "DimensionValue": "general.cdlworker.reactSearch" },
                ],
                "Name": "powerbar",
            },
        });
        Self {
            path: Path::Query,
            body,
        }
    }
}

/// The filters' terms, each followed by `AND `.
fn filter_terms(filters: &FindFilters) -> String {
    let mut terms = String::new();
    if let Some((from, to)) = filters.sent {
        let _ = write!(terms, "sent >= {} AND sent < {} AND ", utc(from), utc(to));
    }
    if filters.attachment {
        terms.push_str("hasattachment:yes AND ");
    }
    if let Some(oid) = &filters.mentions {
        let bare: String = oid.chars().filter(|ch| *ch != '-').collect::<String>().to_lowercase();
        let _ = write!(terms, "mentions:{bare} AND ");
    }
    terms
}

/// A time (ms since the epoch) as the query writes it: `2026-11-30T21:00:00.000Z`.
fn utc(ms: i64) -> String {
    let time =
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        time.year(),
        u8::from(time.month()),
        time.day(),
        time.hour(),
        time.minute(),
        time.second(),
        time.millisecond()
    )
}
