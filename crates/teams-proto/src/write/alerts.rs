//! A meeting's two alerts as the account turns them off (`docs/protocol/calendar.md`, "Turning a meeting's alerts
//! off"): its reminder on the account's calendar event, on Outlook's service, and its "meeting started"
//! notification, which Teams holds back while the meeting's chat is muted.

use serde_json::{Value, json};

use super::{Prepared, Wire};
use crate::endpoint::{Endpoint, Method, Service};

/// The reminder Teams' calendar sets when it is turned on again, its default.
pub const DEFAULT_REMINDER_MINUTES: u32 = 15;

/// `PATCH api/v2.0/me/events/<id>` on Outlook's service with `{"IsReminderOn": false}`, or `{"IsReminderOn": true,
/// "ReminderMinutesBeforeStart": <minutes>}`: the account's own reminder of the event `id` (the middle tier's id, an
/// occurrence's for that occurrence, a series master's for the whole series), nobody else told. The calendar Teams
/// embeds sends Outlook's `UpdateCalendarEvent` for the same change, which Outlook refused for the desktop client's
/// token (500, `ErrorUnexpectedFailure`, live 2026-12-01); this one, on the same service with the same token, saves
/// it. The service answers `200` with the event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetEventReminder {
    id: String,
    minutes: Option<u32>,
}

impl SetEventReminder {
    /// The reminder of the event `id` set `minutes` before its start, or turned off (`None`); `None` without an id.
    #[must_use]
    pub fn new(id: String, minutes: Option<u32>) -> Option<Self> {
        (!id.trim().is_empty()).then_some(Self { id, minutes })
    }

    /// What it sets.
    #[must_use]
    pub fn body(&self) -> Value {
        match self.minutes {
            Some(minutes) => json!({"IsReminderOn": true, "ReminderMinutesBeforeStart": minutes}),
            None => json!({"IsReminderOn": false}),
        }
    }
}

impl Prepared for SetEventReminder {
    fn wire(&self) -> Option<Wire> {
        Some(Wire {
            raw: None,
            service: Service::Outlook,
            method: Method::Patch,
            endpoint: Endpoint::new(["v2.0", "me", "events", self.id.as_str()]),
            headers: Vec::new(),
            body: Some(self.body()),
        })
    }
}

/// `PUT v1/users/ME/conversations/<chat>/properties?name=alerts` with `{"alerts": "true"|"false"}` on the chat
/// service: the account's notifications of the chat on or muted, as the chat's Mute and Unmute send it. While a
/// meeting's chat is muted, Teams shows no "meeting started" notification for it. The service answers `200`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetChatAlerts {
    chat: String,
    on: bool,
}

impl SetChatAlerts {
    /// The chat's notifications `on` or muted; `None` without a chat.
    #[must_use]
    pub fn new(chat: String, on: bool) -> Option<Self> {
        (!chat.trim().is_empty()).then_some(Self { chat, on })
    }
}

impl Prepared for SetChatAlerts {
    fn wire(&self) -> Option<Wire> {
        Some(Wire {
            raw: None,
            service: Service::ChatService,
            method: Method::Put,
            endpoint: Endpoint::new(["v1", "users", "ME", "conversations", self.chat.as_str(), "properties"])
                .with_query("name", "alerts"),
            headers: Vec::new(),
            body: Some(json!({"alerts": if self.on { "true" } else { "false" }})),
        })
    }
}

/// Whether a conversation's own properties (`v1/users/ME/conversations/<id>`'s `properties`, or a CSA chat's) say its
/// notifications are muted: `alerts` `"false"` (or `false`), else `isMuted` `true`.
#[must_use]
pub fn muted_in(conversation: &Value) -> bool {
    let alerts = conversation
        .pointer("/properties/alerts")
        .or_else(|| conversation.get("alerts"));
    match alerts {
        Some(Value::String(text)) => text == "false",
        Some(Value::Bool(on)) => !on,
        _ => conversation.get("isMuted").and_then(Value::as_bool).unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_turned_off_patches_the_event_on_outlook_by_its_middle_tier_id() {
        let wire = SetEventReminder::new("AAMk-a_b=".to_owned(), None)
            .and_then(|write| write.wire())
            .expect("a wire");
        assert_eq!(wire.service(), Service::Outlook);
        assert_eq!(wire.method(), Method::Patch);
        assert_eq!(wire.endpoint().segments(), ["v2.0", "me", "events", "AAMk-a_b="]);
        assert!(wire.endpoint().query().is_empty());
        assert_eq!(wire.body(), Some(&json!({"IsReminderOn": false})));
    }

    #[test]
    fn a_reminder_turned_on_names_its_minutes() {
        let write = SetEventReminder::new("e".to_owned(), Some(DEFAULT_REMINDER_MINUTES)).expect("a write");
        assert_eq!(
            write.body(),
            json!({"IsReminderOn": true, "ReminderMinutesBeforeStart": 15})
        );
        assert!(SetEventReminder::new(" ".to_owned(), None).is_none());
    }

    #[test]
    fn a_chat_is_muted_and_unmuted_by_its_alerts_property() {
        let wire = SetChatAlerts::new("19:meeting_x@thread.v2".to_owned(), false)
            .and_then(|write| write.wire())
            .expect("a wire");
        assert_eq!(wire.service(), Service::ChatService);
        assert_eq!(wire.method(), Method::Put);
        assert_eq!(
            wire.endpoint().segments(),
            [
                "v1",
                "users",
                "ME",
                "conversations",
                "19:meeting_x@thread.v2",
                "properties"
            ]
        );
        assert_eq!(wire.body(), Some(&json!({"alerts": "false"})));
        let on = SetChatAlerts::new("c".to_owned(), true)
            .and_then(|write| write.wire())
            .expect("a wire");
        assert_eq!(on.body(), Some(&json!({"alerts": "true"})));
        assert!(SetChatAlerts::new(String::new(), true).is_none());
    }

    #[test]
    fn a_conversation_reads_muted_from_its_alerts_or_is_muted() {
        assert!(muted_in(&json!({"properties": {"alerts": "false"}})));
        assert!(!muted_in(&json!({"properties": {"alerts": "true"}})));
        assert!(muted_in(&json!({"alerts": false})));
        assert!(muted_in(&json!({"isMuted": true})));
        assert!(!muted_in(&json!({"properties": {}})));
    }
}
