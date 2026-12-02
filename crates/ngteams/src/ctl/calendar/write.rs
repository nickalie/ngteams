//! The calendar writes, each one [`EventWrite`] through the account's [`Core::write_event`] as the calendar's own
//! writes go: the engine sends it through the outbox, one attempt (one more only after a token renewed or a short
//! throttle) and nothing sent again after an outcome that isn't known.
//!
//! - `calendar respond`: the event read whole, then answered as its card's Accept, Tentative and Decline answer it,
//!   only where the card offers them (someone else's standing invitation that asks for an answer, a channel's meeting
//!   the account scheduled not among them). With `series`, the series' master is answered, as the card's "All events
//!   in the series" does. Told to the organizer with the note unless `no_send`, as "Email organizer" unticked.
//! - `calendar create`: the New event form's draft of the fields given, with the form's own defaults for what it
//!   doesn't take (busy, a reminder 15 minutes before, not private, no category, the desktop's time zone). An
//!   address is taken as the form takes a typed one ([`typed_attendee`]); one twice is invited once, as the form
//!   does. Answered with the new event's row.
//! - `calendar cancel`: the event read whole, then removed as its card's removal ([`card_removal`]) does: cancelled
//!   with the note as Cancel meeting does, or deleted as Delete does (an own event with no attendees, one cancelled
//!   already, or another organizer's meeting that its organizer cancelled, as Remove from calendar does). With
//!   `series`, the series' master is read and removed as the master's card removes it, so the state of one
//!   occurrence never removes a series that still stands. Another organizer's meeting that still stands is refused,
//!   as its card offers only Decline there; `respond … decline` is named only where the card offers it. A channel's
//!   meeting that still stands is refused too, as its card cancels it through its channel.
//!
//! - `calendar reminder` and `calendar meeting-started`: the event read whole, then its card's Reminder or Meeting
//!   started switch set, only where the card offers them (a Teams meeting that stands, not all day). The reminder goes
//!   on 15 minutes before or off, for the occurrence or, with `series`, its series' master; the meeting started
//!   notification mutes or unmutes the meeting's chat (none for a channel's meeting, whose chat is the channel). `toggle` reads the state first: the event's reminder, the
//!   chat's properties.
//!
//! A reminder set ([`reminder_set`]) goes to the account's meeting reminders as the card's does, so a reminder turned
//! off doesn't show before their next read.
//!
//! A refusal is [`ErrorCode::NotOffered`]; an outcome that isn't known [`ErrorCode::OutcomeUnknown`], since the write
//! may have been saved. The read-only mode refuses each one ([`ErrorCode::RefusedReadOnly`]).

use teams_core::{
    CalendarEvent, EngineError, EventDraft, EventKind, EventReminder, EventResponse, EventShowAs, EventWrite,
    RsvpAnswer, Touched,
};
use teams_ctl::protocol::{
    CtlError, ErrorCode, EventAction, EventAlert, EventWritten, NewEvent, RepeatChoice, Request, Response, RsvpChoice,
    Toggle, UNANSWERED_EVENT_WRITE, event_times,
};
use teams_ui::Core;
use teams_ui::calendar::event_title;
use teams_ui::calendar_view::{
    CardRemoval, alerted, answerable, card_removal, own_channel_meeting, reminder_on, start_alerts_chat,
};
use teams_ui::event_form::repeat::{Preset, Repeat};
use teams_ui::event_form::{Fields, Slot, text_html, typed_attendee};

use super::{row, unread};
use crate::ctl::address::engine_error;

/// Whether `request` is a calendar write (see the module docs).
#[must_use]
pub fn serves(request: &Request) -> bool {
    matches!(
        request,
        Request::RespondEvent { .. }
            | Request::CreateEvent(_)
            | Request::CancelEvent { .. }
            | Request::SetEventAlert { .. }
    )
}

/// A calendar write's answer, with the reminder it set: the events it touched and their reminder now, for the
/// account's meeting reminders as the card's own write gives them.
pub struct Answered {
    pub response: Response,
    pub reminder: Option<(Touched, EventReminder)>,
}

/// `request`, a calendar write, done on `core` (see the module docs); a new event's row `joinable` as [`row`] says.
///
/// # Errors
/// The read-only mode, an event the service hasn't, a write the app doesn't offer for the event, fields that don't
/// read, or the engine's refusal, failure or unknown outcome.
pub async fn answer(core: &dyn Core, request: &Request, joinable: bool) -> Result<Answered, CtlError> {
    if core.read_only() {
        return Err(CtlError::new(
            ErrorCode::RefusedReadOnly,
            "the read-only app writes nothing",
        ));
    }
    let (write, action) = match request {
        Request::RespondEvent {
            event,
            answer,
            note,
            no_send,
            series,
        } => {
            let full = core
                .calendar_event(event.clone())
                .await
                .map_err(|error| unread(event, &error))?;
            let asked = Rsvp {
                answer: *answer,
                note: note.as_deref(),
                send: !*no_send,
                series: *series,
            };
            respond(&full.event, core.me(), &asked)?
        }
        Request::CancelEvent { event, note, series } => {
            let full = core
                .calendar_event(event.clone())
                .await
                .map_err(|error| unread(event, &error))?;
            let removed = if *series {
                series_master(core, full.event).await?
            } else {
                full.event
            };
            cancel(&removed, core.me(), note.as_deref())?
        }
        Request::CreateEvent(new) => (EventWrite::Create(draft(new)?), EventAction::Created),
        Request::SetEventAlert {
            event,
            alert,
            op,
            series,
        } => {
            let full = core
                .calendar_event(event.clone())
                .await
                .map_err(|error| unread(event, &error))?;
            let asked = Alert {
                alert: *alert,
                op: *op,
                series: *series,
            };
            alert_write(core, &full.event, asked).await?
        }
        _ => return Err(CtlError::new(ErrorCode::BadRequest, "not a calendar write")),
    };
    let target = target(&write).or_else(|| match request {
        Request::SetEventAlert { event, .. } => Some(event.clone()),
        _ => None,
    });
    let reminder = reminder_set(&write);
    let written = core.write_event(write).await.map_err(|error| not_written(&error))?;
    let created = written.created.map(|event| Box::new(row(&event, joinable)));
    Ok(Answered {
        response: Response::EventWritten(EventWritten {
            action,
            id: created.as_ref().map(|event| event.id.clone()).or(target),
            event: created,
        }),
        reminder,
    })
}

/// The events `write` touches and their reminder now, when it sets a reminder.
#[must_use]
pub fn reminder_set(write: &EventWrite) -> Option<(Touched, EventReminder)> {
    match write {
        EventWrite::Reminder { minutes, .. } => Some((
            write.touched(),
            minutes.map_or(EventReminder::Off, EventReminder::Before),
        )),
        _ => None,
    }
}

/// What `calendar respond` asks: the answer, its note, whether the organizer is told, and for the whole series or not.
#[derive(Clone, Copy, Debug)]
pub struct Rsvp<'a> {
    pub answer: RsvpChoice,
    pub note: Option<&'a str>,
    pub send: bool,
    pub series: bool,
}

/// The answer `asked` to `event`, an invitation of the account `me` (its MRI), as its card gives it (see the module
/// docs).
///
/// # Errors
/// [`ErrorCode::NotOffered`] where the card offers no answer, or `series` for an event of no series.
pub fn respond(event: &CalendarEvent, me: &str, asked: &Rsvp<'_>) -> Result<(EventWrite, EventAction), CtlError> {
    let title = event_title(event);
    if !answerable(event, me) {
        return Err(CtlError::new(ErrorCode::NotOffered, unanswerable(event, me, &title)));
    }
    let id = scope(event, asked.series)?;
    let (answer, action) = match asked.answer {
        RsvpChoice::Accept => (RsvpAnswer::Accept, EventAction::Accepted),
        RsvpChoice::Tentative => (RsvpAnswer::Tentative, EventAction::Tentative),
        RsvpChoice::Decline => (RsvpAnswer::Decline, EventAction::Declined),
    };
    let write = EventWrite::Respond {
        id,
        answer,
        send: asked.send,
        comment: asked.send.then(|| note(asked.note)).flatten(),
    };
    Ok((write, action))
}

/// What `calendar reminder` and `calendar meeting-started` ask: the alert, its state, and for the whole series or not.
#[derive(Clone, Copy, Debug)]
pub struct Alert {
    pub alert: EventAlert,
    pub op: Toggle,
    pub series: bool,
}

/// The switch `asked` of `event`'s card set (see the module docs).
///
/// # Errors
/// [`ErrorCode::NotOffered`] where the card offers no such switch, or `series` for an event of no series.
pub async fn alert_write(
    core: &dyn Core,
    event: &CalendarEvent,
    asked: Alert,
) -> Result<(EventWrite, EventAction), CtlError> {
    let title = event_title(event);
    if !alerted(event) {
        return Err(CtlError::new(
            ErrorCode::NotOffered,
            format!("{title} is no Teams meeting that stands: its card has no alerts"),
        ));
    }
    match asked.alert {
        EventAlert::Reminder => {
            let id = scope(event, asked.series)?;
            let on = switched(asked.op, reminder_on(event.reminder));
            let minutes = on.then_some(teams_proto::DEFAULT_REMINDER_MINUTES);
            let action = if on {
                EventAction::ReminderOn
            } else {
                EventAction::ReminderOff
            };
            Ok((EventWrite::Reminder { id, minutes }, action))
        }
        EventAlert::MeetingStarted => {
            let Some(chat) = start_alerts_chat(event).map(str::to_owned) else {
                return Err(CtlError::new(
                    ErrorCode::NotOffered,
                    format!("{title} has no meeting chat of its own to mute"),
                ));
            };
            let on = match asked.op {
                Toggle::On => true,
                Toggle::Off => false,
                Toggle::Toggle => core
                    .channel_data(teams_proto::ChannelRead::Preferences { channel: chat.clone() })
                    .await
                    .is_ok_and(|data| teams_proto::muted_in(&data.0)),
            };
            let action = if on {
                EventAction::MeetingStartedOn
            } else {
                EventAction::MeetingStartedOff
            };
            Ok((EventWrite::StartAlerts { chat, on }, action))
        }
    }
}

/// The state `op` asks of a switch that is `on` now.
fn switched(op: Toggle, on: bool) -> bool {
    match op {
        Toggle::On => true,
        Toggle::Off => false,
        Toggle::Toggle => !on,
    }
}

/// The master of `event`'s series, read whole (a master is its own).
///
/// # Errors
/// [`ErrorCode::NotOffered`] for an event of no series; a master that doesn't read gives its read's code
/// ([`unread`]), with a message that names `event`.
async fn series_master(core: &dyn Core, event: CalendarEvent) -> Result<CalendarEvent, CtlError> {
    let master = scope(&event, true)?;
    if master == event.id {
        return Ok(event);
    }
    let full = core.calendar_event(master.clone()).await.map_err(|error| {
        let mut failed = unread(&master, &error);
        failed.message = format!("the series of {} couldn't be read ({error})", event.id);
        failed
    })?;
    Ok(full.event)
}

/// The cancellation of `event`, an event of the account `me` (its MRI), with `message`, as its card cancels it (see the
/// module docs); a whole series is cancelled through its master ([`series_master`]).
///
/// # Errors
/// [`ErrorCode::NotOffered`] for another organizer's or a channel's meeting that still stands.
pub fn cancel(event: &CalendarEvent, me: &str, message: Option<&str>) -> Result<(EventWrite, EventAction), CtlError> {
    let title = event_title(event);
    let refused = |why: String| Err(CtlError::new(ErrorCode::NotOffered, why));
    let delete = match card_removal(event, me) {
        Some(CardRemoval::CancelMeeting) => false,
        Some(CardRemoval::Delete | CardRemoval::RemoveFromCalendar) => true,
        Some(CardRemoval::CancelChannel) => {
            return refused(format!(
                "{title} is a channel's meeting: cancel it in the app, from its channel's calendar"
            ));
        }
        None => {
            let organizer = event
                .organizer_name
                .as_deref()
                .or(event.organizer_address.as_deref())
                .unwrap_or("someone else");
            let why = format!("{organizer} organizes {title}: only the organizer cancels it");
            if !answerable(event, me) {
                return refused(why);
            }
            return refused(format!(
                "{why}. `ngteamsctl calendar respond {} decline` declines it",
                event.id
            ));
        }
    };
    let id = event.id.clone();
    if delete {
        return Ok((EventWrite::Delete { id }, EventAction::Deleted));
    }
    let write = EventWrite::Cancel {
        id,
        chat: event.meeting_chat.clone(),
        message: note(message),
    };
    Ok((write, EventAction::Cancelled))
}

/// Why the card offers no answer to `event` of the account `me`, titled `title`.
fn unanswerable(event: &CalendarEvent, me: &str, title: &str) -> String {
    if event.is_organizer || event.response == EventResponse::Organizer || own_channel_meeting(event, me) {
        format!("you organize {title}: only its attendees answer it")
    } else if event.cancelled {
        format!("{title} is cancelled: it takes no answer")
    } else {
        format!("{title} asks for no answer")
    }
}

/// The event a write to `event` goes to: its series' master for the whole series (a master is its own).
fn scope(event: &CalendarEvent, series: bool) -> Result<String, CtlError> {
    if !series {
        return Ok(event.id.clone());
    }
    match (&event.kind, &event.series_master_id) {
        (EventKind::RecurringMaster, _) => Ok(event.id.clone()),
        (kind, Some(master)) if kind.recurring() => Ok(master.clone()),
        _ => Err(CtlError::new(
            ErrorCode::NotOffered,
            format!("{} is no part of a series", event_title(event)),
        )),
    }
}

/// A note as the card sends it: trimmed, none when blank.
fn note(text: Option<&str>) -> Option<String> {
    text.map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
}

/// The New event form's draft of `new` (see the module docs).
///
/// # Errors
/// [`ErrorCode::BadRequest`] for times that don't read ([`event_times`]) or an address that isn't one.
pub fn draft(new: &NewEvent) -> Result<EventDraft, CtlError> {
    let (start, end, until) = event_times(new)?;
    let slot = Slot {
        start,
        end,
        all_day: new.all_day,
    };
    let mut attendees: Vec<teams_core::EventAttendee> = Vec::new();
    let typed = new.attendees.iter().map(|text| (text, true));
    for (text, required) in typed.chain(new.optional.iter().map(|text| (text, false))) {
        let attendee = typed_attendee(text, required).ok_or_else(|| {
            CtlError::new(
                ErrorCode::BadRequest,
                format!("{text:?} isn't an address (name@domain.tld)"),
            )
        })?;
        let address = attendee.address.to_lowercase();
        attendees.retain(|known| known.address.to_lowercase() != address);
        attendees.push(attendee);
    }
    let recurrence = new.repeat.map(|choice| {
        let repeat = Repeat {
            until,
            ..Repeat::preset(preset(choice), start.date())
        };
        repeat.recurrence(start.date(), None)
    });
    let fields = Fields {
        subject: new.subject.clone(),
        slot,
        zones: None,
        attendees,
        location: new.location.clone().unwrap_or_default(),
        body_html: text_html(new.body.as_deref().unwrap_or_default()),
        online: new.online,
        show_as: EventShowAs::Busy,
        reminder: Some(15),
        private: false,
        categories: Vec::new(),
        recurrence,
    };
    Ok(fields.draft())
}

fn preset(choice: RepeatChoice) -> Preset {
    match choice {
        RepeatChoice::Weekdays => Preset::Weekdays,
        RepeatChoice::Daily => Preset::Daily,
        RepeatChoice::Weekly => Preset::Weekly,
        RepeatChoice::Monthly => Preset::Monthly,
        RepeatChoice::Yearly => Preset::Yearly,
    }
}

/// The event `write` goes to, before it is written: none for a new one.
fn target(write: &EventWrite) -> Option<String> {
    match write {
        EventWrite::Respond { id, .. }
        | EventWrite::Cancel { id, .. }
        | EventWrite::Delete { id }
        | EventWrite::Update { id, .. }
        | EventWrite::Reminder { id, .. } => Some(id.clone()),
        _ => None,
    }
}

/// The error of a write the engine didn't confirm: [`ErrorCode::OutcomeUnknown`] when it may have been saved,
/// otherwise the engine's.
fn not_written(error: &EngineError) -> CtlError {
    if matches!(error, EngineError::EventUncertain { .. }) {
        return CtlError::new(ErrorCode::OutcomeUnknown, format!("{error}. {UNANSWERED_EVENT_WRITE}"));
    }
    engine_error(error)
}

#[cfg(test)]
mod tests {
    use teams_proto::RecurrencePattern as Pattern;

    use super::*;

    const ME: &str = "8:orgid:00000000-0000-4000-8000-00000000000a";

    /// A made-up event of `kind` with the account's answer `response`.
    fn event(kind: &str, response: &str) -> CalendarEvent {
        let fields = format!(
            r#"{{"objectId": "AAMkMadeUpOccurrence", "subject": "Made-up", "eventType": "{kind}",
            "seriesMasterId": "AAMkMadeUpSeries", "startTime": "2026-11-02T10:00:00Z", "endTime": "2026-11-02T10:30:00Z",
            "isOrganizer": {organizer}, "myResponseType": "{response}", "organizerName": "Avery Example",
            "organizerAddress": "avery@example.com", "skypeTeamsData": "{{\"cid\": \"19:meeting_MadeUp@thread.v2\"}}",
            "attendees": [{{"name": "Avery Example", "address": "avery@example.com"}},
                          {{"name": "Lab Account A", "address": "a@example.com"}}]}}"#,
            organizer = response == "Organizer",
        );
        CalendarEvent::stored(&fields).unwrap()
    }

    fn rsvp(answer: RsvpChoice, note: Option<&str>, send: bool, series: bool) -> Rsvp<'_> {
        Rsvp {
            answer,
            note,
            send,
            series,
        }
    }

    #[test]
    fn each_answer_goes_to_the_occurrence_or_the_series_with_its_note_when_sent() {
        let invitation = event("Occurrence", "NotResponded");
        let (write, action) = respond(
            &invitation,
            ME,
            &rsvp(RsvpChoice::Accept, Some(" See you "), true, false),
        )
        .unwrap();
        assert_eq!(action, EventAction::Accepted);
        assert_eq!(
            write,
            EventWrite::Respond {
                id: "AAMkMadeUpOccurrence".to_owned(),
                answer: RsvpAnswer::Accept,
                send: true,
                comment: Some("See you".to_owned()),
            }
        );
        let (write, action) = respond(&invitation, ME, &rsvp(RsvpChoice::Tentative, None, true, true)).unwrap();
        assert_eq!(action, EventAction::Tentative);
        assert!(
            matches!(&write, EventWrite::Respond { id, comment: None, .. } if id == "AAMkMadeUpSeries"),
            "{write:?}"
        );
        let (write, action) = respond(
            &invitation,
            ME,
            &rsvp(RsvpChoice::Decline, Some("dropped"), false, false),
        )
        .unwrap();
        assert_eq!(action, EventAction::Declined);
        assert!(
            matches!(
                &write,
                EventWrite::Respond {
                    answer: RsvpAnswer::Decline,
                    send: false,
                    comment: None,
                    ..
                }
            ),
            "{write:?}"
        );
        let (blank, _) = respond(&invitation, ME, &rsvp(RsvpChoice::Accept, Some("  "), true, false)).unwrap();
        assert!(matches!(blank, EventWrite::Respond { comment: None, .. }), "{blank:?}");
    }

    #[test]
    fn an_answer_the_card_does_not_offer_is_refused() {
        let accept = rsvp(RsvpChoice::Accept, None, true, false);
        for (event, why) in [
            (
                event("Single", "Organizer"),
                "you organize Made-up: only its attendees answer it",
            ),
            (event("Single", "None"), "Made-up asks for no answer"),
        ] {
            let error = respond(&event, ME, &accept).unwrap_err();
            assert_eq!((error.code, error.message.as_str()), (ErrorCode::NotOffered, why));
        }
        let mut cancelled = event("Single", "Accepted");
        cancelled.cancelled = true;
        assert_eq!(
            respond(&cancelled, ME, &accept).unwrap_err().code,
            ErrorCode::NotOffered
        );
        let mut single = event("Single", "Accepted");
        single.series_master_id = None;
        let error = respond(&single, ME, &rsvp(RsvpChoice::Accept, None, true, true)).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (ErrorCode::NotOffered, "Made-up is no part of a series")
        );
        let mut master = event("Single", "Accepted");
        master.kind = EventKind::RecurringMaster;
        master.series_master_id = None;
        let (write, _) = respond(&master, ME, &rsvp(RsvpChoice::Accept, None, true, true)).unwrap();
        assert!(matches!(&write, EventWrite::Respond { id, .. } if id == "AAMkMadeUpOccurrence"));
    }

    #[test]
    fn an_own_meeting_is_cancelled_with_its_note_and_an_own_event_alone_is_deleted() {
        let own = event("Occurrence", "Organizer");
        let (write, action) = cancel(&own, ME, Some(" Moved ")).unwrap();
        assert_eq!(action, EventAction::Cancelled);
        assert_eq!(
            write,
            EventWrite::Cancel {
                id: "AAMkMadeUpOccurrence".to_owned(),
                chat: Some("19:meeting_MadeUp@thread.v2".to_owned()),
                message: Some("Moved".to_owned()),
            }
        );
        let mut with_organizer = own.clone();
        with_organizer
            .attendees
            .retain(|attendee| attendee.address.as_deref() == Some("avery@example.com"));
        let (write, action) = cancel(&with_organizer, ME, Some("Moved")).unwrap();
        assert_eq!(
            action,
            EventAction::Cancelled,
            "the card cancels while it lists an attendee: {write:?}"
        );
        let mut alone = own.clone();
        alone.attendees.clear();
        let (write, action) = cancel(&alone, ME, Some("nobody reads it")).unwrap();
        assert_eq!(action, EventAction::Deleted);
        assert_eq!(
            write,
            EventWrite::Delete {
                id: "AAMkMadeUpOccurrence".to_owned()
            }
        );
    }

    #[test]
    fn a_cancel_of_another_organizer_s_standing_event_is_refused_and_a_cancelled_one_deleted() {
        let error = cancel(&event("Single", "Accepted"), ME, None).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotOffered);
        assert_eq!(
            error.message,
            "Avery Example organizes Made-up: only the organizer cancels it. `ngteamsctl calendar respond \
             AAMkMadeUpOccurrence decline` declines it"
        );
        let unanswerable = event("Single", "None");
        let error = cancel(&unanswerable, ME, None).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::NotOffered,
                "Avery Example organizes Made-up: only the organizer cancels it"
            )
        );
        for response in ["Organizer", "Accepted"] {
            let mut cancelled = event("Single", response);
            cancelled.cancelled = true;
            let (write, action) = cancel(&cancelled, ME, Some("note")).unwrap();
            assert_eq!(
                (write, action),
                (
                    EventWrite::Delete {
                        id: cancelled.id.clone()
                    },
                    EventAction::Deleted
                )
            );
        }
    }

    #[test]
    fn a_whole_series_is_removed_as_its_master_s_card_removes_it() {
        let mut single = event("Single", "Accepted");
        single.cancelled = true;
        single.series_master_id = None;
        let error = scope(&single, true).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (ErrorCode::NotOffered, "Canceled: Made-up is no part of a series")
        );
        let mut master = event("Occurrence", "Accepted");
        master.kind = EventKind::RecurringMaster;
        master.id = "AAMkMadeUpSeries".to_owned();
        let error = cancel(&master, ME, None).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotOffered);
        master.cancelled = true;
        let (write, action) = cancel(&master, ME, None).unwrap();
        assert_eq!(
            (write, action),
            (EventWrite::Delete { id: master.id.clone() }, EventAction::Deleted)
        );
        let mut own = event("Occurrence", "Organizer");
        own.kind = EventKind::RecurringMaster;
        own.id = "AAMkMadeUpSeries".to_owned();
        let (write, action) = cancel(&own, ME, Some("note")).unwrap();
        assert_eq!(action, EventAction::Cancelled);
        assert!(matches!(write, EventWrite::Cancel { id, .. } if id == own.id));
    }

    #[test]
    fn a_channel_s_meeting_the_account_scheduled_is_neither_answered_nor_cancelled_until_it_is_cancelled() {
        let fields = format!(
            r#"{{"objectId": "AAMkMadeUpChannelMeeting", "subject": "Made-up", "eventType": "Single",
            "startTime": "2026-11-02T10:00:00Z", "endTime": "2026-11-02T10:30:00Z", "isOrganizer": false,
            "myResponseType": "NotResponded", "iCalUID": "040000008200E00074C5B7101A82E008",
            "skypeTeamsData": "{{\"cid\": \"19:MadeUpChannel@thread.tacv2\", \"uid\": \"{ME}\"}}"}}"#
        );
        let meeting = CalendarEvent::stored(&fields).unwrap();
        assert!(own_channel_meeting(&meeting, ME));
        let error = respond(&meeting, ME, &rsvp(RsvpChoice::Accept, None, true, false)).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::NotOffered,
                "you organize Made-up: only its attendees answer it"
            )
        );
        let error = cancel(&meeting, ME, None).unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::NotOffered,
                "Made-up is a channel's meeting: cancel it in the app, from its channel's calendar"
            )
        );
        let mut cancelled = meeting.clone();
        cancelled.cancelled = true;
        let (write, action) = cancel(&cancelled, ME, None).unwrap();
        assert_eq!(
            (write, action),
            (EventWrite::Delete { id: meeting.id.clone() }, EventAction::Deleted)
        );
    }

    #[test]
    fn a_new_event_is_the_form_s_draft_with_its_attendees_once_and_its_series() {
        let new = NewEvent {
            subject: " Planning ".to_owned(),
            start: "2026-11-02T10:00".to_owned(),
            minutes: Some(45),
            attendees: vec!["avery@example.com".to_owned(), "riley@example.com".to_owned()],
            optional: vec!["Avery@example.com".to_owned(), "casey@example.com".to_owned()],
            location: Some("Room 1".to_owned()),
            body: Some("Line one\nLine <two>".to_owned()),
            online: true,
            repeat: Some(RepeatChoice::Weekly),
            until: Some("2026-11-30".to_owned()),
            ..NewEvent::default()
        };
        let draft = draft(&new).unwrap();
        assert_eq!(draft.subject, "Planning");
        assert_eq!(draft.end.ms - draft.start.ms, 45 * 60_000);
        let invited: Vec<(&str, bool)> = draft
            .attendees
            .iter()
            .map(|attendee| (attendee.address.as_str(), attendee.required))
            .collect();
        assert_eq!(
            invited,
            [
                ("riley@example.com", true),
                ("Avery@example.com", false),
                ("casey@example.com", false)
            ]
        );
        assert_eq!(draft.location, "Room 1");
        assert_eq!(draft.body_html, "<div>Line one</div><div>Line &lt;two&gt;</div>");
        assert!(draft.online && !draft.all_day && !draft.private);
        assert_eq!((draft.show_as, draft.reminder_minutes), (EventShowAs::Busy, Some(15)));
        let recurrence = draft.recurrence.unwrap();
        assert!(
            matches!(recurrence.pattern, Pattern::Weekly { interval: 1, .. }),
            "{recurrence:?}"
        );
        assert!(recurrence.end.is_some());
    }

    #[test]
    fn an_all_day_event_and_bad_fields_read_as_the_form_takes_them() {
        let all_day = NewEvent {
            start: "2026-11-02".to_owned(),
            end: Some("2026-11-03".to_owned()),
            all_day: true,
            ..NewEvent::default()
        };
        let draft = draft(&all_day).unwrap();
        assert!(draft.all_day && draft.attendees.is_empty() && draft.recurrence.is_none());
        assert_eq!(draft.end.ms - draft.start.ms, 2 * 86_400_000);
        let typo = NewEvent {
            start: "2026-11-02T10:00".to_owned(),
            attendees: vec!["avery at example".to_owned()],
            ..NewEvent::default()
        };
        let error = super::draft(&typo).unwrap_err();
        assert_eq!(error.code, ErrorCode::BadRequest);
        assert_eq!(
            error.message,
            r#""avery at example" isn't an address (name@domain.tld)"#
        );
    }

    #[test]
    fn an_outcome_that_is_not_known_says_so_and_other_failures_stay_the_engine_s() {
        let uncertain = not_written(&EngineError::EventUncertain {
            kind: "answer",
            why: "timeout".to_owned(),
        });
        assert_eq!(uncertain.code, ErrorCode::OutcomeUnknown);
        assert!(
            uncertain
                .message
                .starts_with("the event's answer may have been saved: timeout. `ngteamsctl calendar`"),
            "{}",
            uncertain.message
        );
        let failed = not_written(&EngineError::EventNotSaved {
            kind: "answer",
            why: "the service answered 500".to_owned(),
        });
        assert_eq!(
            (failed.code, failed.message.as_str()),
            (
                ErrorCode::Engine,
                "the event's answer wasn't saved: the service answered 500"
            )
        );
        assert_eq!(not_written(&EngineError::Stopped).code, ErrorCode::Stopped);
    }

    /// An engine whose meeting chat reads muted or not, and that does nothing else.
    struct Chat {
        muted: bool,
    }

    macro_rules! stopped {
        ($($name:ident($($arg:ty),*) -> $out:ty;)*) => {
            $(fn $name(&self, $(_: $arg),*) -> teams_core::Reply<$out> {
                teams_core::Reply::ready(Err(EngineError::Stopped))
            })*
        };
    }

    impl Core for Chat {
        fn me(&self) -> &str {
            ME
        }

        fn channel_data(&self, _: teams_proto::ChannelRead) -> teams_core::Reply<teams_proto::ChannelData> {
            let alerts = if self.muted { "false" } else { "true" };
            teams_core::Reply::ready(Ok(teams_proto::ChannelData(
                serde_json::json!({"properties": {"alerts": alerts}}),
            )))
        }

        stopped! {
            write(teams_core::Action) -> teams_store::OutboxEntry;
            resend(i64) -> teams_store::OutboxEntry;
            transient(teams_core::Transient) -> teams_core::TransientSent;
            own_availability(teams_core::OwnStatus) -> teams_core::TransientSent;
            sync() -> teams_core::CatchUpReport;
            load_older(String) -> Option<teams_core::sync::Synced>;
            conversations(usize) -> Vec<teams_store::Conversation>;
            messages(String, Option<teams_store::PageCursor>, usize) -> teams_store::MessagePage;
            message(String, String) -> Option<teams_store::Message>;
            reactions(String, String) -> Vec<teams_store::Reaction>;
            members(String) -> Vec<teams_store::Member>;
            unread_count(String) -> u64;
            person(String) -> teams_core::Person;
            presence(String) -> teams_core::Availability;
            reaction_animation(String) -> Option<teams_core::Strip>;
            message_picture(String) -> Option<teams_core::PictureBytes>;
            file_thumbnail(String) -> Option<teams_core::PictureBytes>;
            file_stream(String, u64, u64) -> teams_core::FileStream;
            file_size(String) -> u64;
            recent_reactions(usize) -> Vec<String>;
            frequent_reactions(usize) -> Vec<String>;
            read_horizon(String) -> Option<teams_store::ReadHorizon>;
            history_complete(String) -> Option<bool>;
            outbox_entry(i64) -> Option<teams_store::OutboxEntry>;
            outbox_unsettled(String) -> Vec<teams_store::OutboxEntry>;
            left_by_earlier_runs() -> Vec<teams_store::OutboxEntry>;
            search(String, Vec<String>, usize) -> Vec<teams_store::SearchHit>;
            teams() -> Option<Vec<teams_store::Team>>;
            chat_listing() -> teams_core::ChatListing;
            sync_conversation(String) -> teams_core::sync::Synced;
            reply_roots(String) -> Vec<(String, String)>;
            call(teams_core::CallAction) -> teams_core::CallId;
            calendar(i64, i64) -> Vec<CalendarEvent>;
            stored_calendar(i64, i64) -> Vec<CalendarEvent>;
        }
    }

    /// `asked` of `event` on an engine whose meeting chat is `muted`, which answers at once.
    fn alert(event: &CalendarEvent, muted: bool, asked: Alert) -> Result<(EventWrite, EventAction), CtlError> {
        let core = Chat { muted };
        let mut write = std::pin::pin!(alert_write(&core, event, asked));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match write.as_mut().poll(&mut context) {
            std::task::Poll::Ready(done) => done,
            std::task::Poll::Pending => Err(CtlError::new(ErrorCode::Engine, "the engine didn't answer")),
        }
    }

    fn meeting(kind: &str) -> CalendarEvent {
        let mut meeting = event(kind, "Accepted");
        meeting.online = true;
        meeting
    }

    const fn asked(alert: EventAlert, op: Toggle, series: bool) -> Alert {
        Alert { alert, op, series }
    }

    #[test]
    fn only_a_reminder_write_gives_the_reminder_it_set() {
        let off = EventWrite::Reminder {
            id: "AAMkMadeUp".to_owned(),
            minutes: None,
        };
        assert_eq!(reminder_set(&off), Some((off.touched(), EventReminder::Off)));
        let on = EventWrite::Reminder {
            id: "AAMkMadeUp".to_owned(),
            minutes: Some(15),
        };
        assert_eq!(reminder_set(&on), Some((on.touched(), EventReminder::Before(15))));
        let mute = EventWrite::StartAlerts {
            chat: "19:meeting_MadeUp@thread.v2".to_owned(),
            on: false,
        };
        assert_eq!(reminder_set(&mute), None);
    }

    #[test]
    fn a_reminder_goes_to_the_occurrence_or_its_series_and_toggle_turns_it_over() {
        let mut occurrence = meeting("Occurrence");
        occurrence.reminder = teams_core::EventReminder::Before(15);
        let (write, action) = alert(&occurrence, false, asked(EventAlert::Reminder, Toggle::Off, true)).unwrap();
        assert_eq!(action, EventAction::ReminderOff);
        assert_eq!(
            write,
            EventWrite::Reminder {
                id: "AAMkMadeUpSeries".to_owned(),
                minutes: None
            }
        );
        let (write, _) = alert(&occurrence, false, asked(EventAlert::Reminder, Toggle::Toggle, false)).unwrap();
        assert_eq!(
            write,
            EventWrite::Reminder {
                id: "AAMkMadeUpOccurrence".to_owned(),
                minutes: None
            }
        );
        occurrence.reminder = teams_core::EventReminder::Off;
        let (write, action) = alert(&occurrence, false, asked(EventAlert::Reminder, Toggle::Toggle, false)).unwrap();
        assert_eq!(action, EventAction::ReminderOn);
        assert_eq!(
            write,
            EventWrite::Reminder {
                id: "AAMkMadeUpOccurrence".to_owned(),
                minutes: Some(teams_proto::DEFAULT_REMINDER_MINUTES)
            }
        );
    }

    #[test]
    fn the_meeting_started_toggle_unmutes_a_muted_chat_and_mutes_an_unmuted_one() {
        let single = meeting("Single");
        let chat = "19:meeting_MadeUp@thread.v2".to_owned();
        for (muted, on, action) in [
            (true, true, EventAction::MeetingStartedOn),
            (false, false, EventAction::MeetingStartedOff),
        ] {
            let done = alert(&single, muted, asked(EventAlert::MeetingStarted, Toggle::Toggle, false)).unwrap();
            assert_eq!(done, (EventWrite::StartAlerts { chat: chat.clone(), on }, action));
        }
    }

    #[test]
    fn a_switch_the_card_does_not_offer_is_refused() {
        let reminder = asked(EventAlert::Reminder, Toggle::Off, false);
        let mut offline = meeting("Single");
        offline.online = false;
        let mut cancelled = meeting("Single");
        cancelled.cancelled = true;
        let mut all_day = meeting("Single");
        all_day.all_day = true;
        for event in [offline, cancelled, all_day] {
            assert_eq!(alert(&event, false, reminder).unwrap_err().code, ErrorCode::NotOffered);
        }
        let mut channel = meeting("Single");
        channel.meeting_chat = Some("19:MadeUpChannel@thread.tacv2".to_owned());
        let error = alert(&channel, false, asked(EventAlert::MeetingStarted, Toggle::Off, false)).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotOffered);
        assert!(
            alert(&channel, false, reminder).is_ok(),
            "a channel's meeting keeps its reminder"
        );
    }
}
