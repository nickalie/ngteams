//! A meeting's two alerts on its card (`docs/protocol/calendar.md`, "Turning a meeting's alerts off"): **Reminder**,
//! the account's own reminder of the event, which Teams' calendar keeps on the event (its reminder menu's "Don't
//! remind me", saved on Outlook's service, so every device stops); and **Meeting started**, the "meeting started"
//! notification, which Teams holds back while the meeting's chat is muted (the chat's Mute). Each is a switch of its
//! own. An occurrence's reminder asks first, as Teams' calendar does: "This event" or "All events in the series" (its
//! master's reminder). A series has one chat, so its meeting started switch is the whole series'. A switch off shows
//! a crossed-out bell, as Teams marks a muted chat. A channel's meeting has no Meeting started switch: its chat is
//! the channel, whose mute silences every post there, and no capture showed what Teams does for one.

use std::rc::Rc;

use gpui::{AsyncApp, Context, InteractiveElement as _, ParentElement as _, Styled as _, WeakEntity, div, px, rgb};
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::switch::Switch;
use teams_core::{CalendarEvent, EventReminder, EventWrite};

use super::CalendarView;
use crate::icons::{Glyph, selected_by};
use crate::l10n::{plural, tr};
use crate::theme::Palette;

/// What the card says when a reminder's change didn't go through.
pub const REMINDER_NOT_CHANGED: &str = "The reminder couldn't be changed. Check the connection, then try again.";
/// What the card says when the meeting started notification's change didn't go through.
pub const START_ALERTS_NOT_CHANGED: &str =
    "The meeting started notification couldn't be changed. Check the connection, then try again.";

/// The card's alerts of its meeting: the reminder as the event says, the meeting chat muted or not once read, a
/// reminder's change that waits for its scope, and what is being sent.
pub(super) struct CardAlerts {
    /// The event whose card it is.
    event: String,
    /// The meeting's chat, whose muting holds the meeting started notification back.
    chat: Option<String>,
    reminder: EventReminder,
    /// The chat is muted; `None` until its properties are read.
    muted: Option<bool>,
    /// A reminder turned on (`true`) or off that waits for "This event" or "All events in the series".
    asking: Option<bool>,
    sending: bool,
    /// A reminder was sent from the card and not refused: a whole read asked before it no longer tells its reminder.
    reminder_sent: bool,
    /// What the card says about a change of its alerts that didn't go through; it goes with the card.
    notice: Option<&'static str>,
}

impl CardAlerts {
    /// Whether the reminder is on: a reminder the event doesn't name is Outlook's default, on.
    fn reminder_on(&self) -> bool {
        reminder_on(self.reminder)
    }

    fn reminder_caption(&self) -> String {
        match self.reminder {
            EventReminder::Off => tr("Don't remind me").to_owned(),
            EventReminder::Before(0) => tr("At time of event").to_owned(),
            EventReminder::Before(minutes) => before(minutes),
            EventReminder::Unknown => before(teams_proto::DEFAULT_REMINDER_MINUTES),
        }
    }
}

/// Teams' words for a reminder `minutes` before the start ("15 minutes before", "1 hour before", "1 day before").
fn before(minutes: u32) -> String {
    let (count, one, other) = match minutes {
        minutes if minutes % (7 * 24 * 60) == 0 => (minutes / (7 * 24 * 60), "{0} week before", "{0} weeks before"),
        minutes if minutes % (24 * 60) == 0 => (minutes / (24 * 60), "{0} day before", "{0} days before"),
        minutes if minutes % 60 == 0 => (minutes / 60, "{0} hour before", "{0} hours before"),
        minutes => (minutes, "{0} minute before", "{0} minutes before"),
    };
    plural(u64::from(count), one, other)
}

/// Whether `reminder` is on: a reminder the event doesn't name is Outlook's default, on.
#[must_use]
pub fn reminder_on(reminder: EventReminder) -> bool {
    reminder != EventReminder::Off
}

/// Whether `event`'s card offers its alerts (in a build that writes): a Teams meeting that stands, not all day.
#[must_use]
pub fn alerted(event: &CalendarEvent) -> bool {
    event.online && !event.cancelled && !event.all_day
}

/// The chat whose mute the card's Meeting started switch sets for `event`: its meeting chat, none for a channel's
/// meeting (see the module docs).
#[must_use]
pub fn start_alerts_chat(event: &CalendarEvent) -> Option<&str> {
    if event.channel_meeting.is_some() {
        return None;
    }
    event
        .meeting_chat
        .as_deref()
        .filter(|chat| !teams_proto::is_team_thread_id(chat))
}

impl CalendarView {
    /// Makes the card's alerts ready for `event` and reads whether its chat is muted.
    pub(super) fn ready_alerts(&mut self, event: &CalendarEvent, cx: &mut Context<Self>) {
        if self.core.read_only() || !alerted(event) {
            self.alerts = None;
            return;
        }
        let chat = start_alerts_chat(event).map(str::to_owned);
        self.alerts = Some(CardAlerts {
            event: event.id.clone(),
            chat: chat.clone(),
            reminder: event.reminder,
            muted: None,
            asking: None,
            sending: false,
            reminder_sent: false,
            notice: None,
        });
        let Some(chat) = chat else { return };
        let read = self
            .core
            .channel_data(teams_proto::ChannelRead::Preferences { channel: chat });
        let id = event.id.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            // a chat whose properties don't read counts as not muted: Teams shows its notification
            let muted = read.await.is_ok_and(|data| teams_proto::muted_in(&data.0));
            let _ = this.update(cx, |view, cx| {
                if let Some(alerts) = view.alerts.as_mut().filter(|alerts| alerts.event == id) {
                    alerts.muted = Some(muted);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The carded event was read whole: its reminder as the event read whole says it.
    pub(super) fn alerts_read(&mut self, id: &str, reminder: EventReminder) {
        if let Some(alerts) = self.alerts.as_mut().filter(|alerts| alerts.event == id)
            && reminder != EventReminder::Unknown
            && !alerts.reminder_sent
        {
            alerts.reminder = reminder;
        }
    }

    /// What the open card says about a change of its alerts that didn't go through.
    #[must_use]
    pub fn card_notice(&self) -> Option<&'static str> {
        self.alerts.as_ref().and_then(|alerts| alerts.notice)
    }

    /// Shows `notice` on the card of `carded`, or in the calendar's bar when that card has closed.
    fn alerts_say(&mut self, carded: &str, notice: &'static str, cx: &mut Context<Self>) {
        let shown = self.card.as_ref().is_some_and(|shown| shown.event.id == carded);
        match self.alerts.as_mut().filter(|alerts| shown && alerts.event == carded) {
            Some(alerts) => {
                alerts.notice = Some(notice);
                cx.notify();
            }
            None => self.say(notice, cx),
        }
    }

    /// The card's Reminder and Meeting started switches (see the module docs).
    pub(super) fn alerts_view(
        &self,
        event: &CalendarEvent,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let alerts = self.alerts.as_ref().filter(|alerts| alerts.event == event.id)?;
        let reminder = alert_row(
            ("Reminder", alerts.reminder_caption()),
            alerts.reminder_on(),
            alerts.sending,
            palette,
            selected_by(
                "calendar-card-reminder",
                Switch::new("calendar-card-reminder")
                    .checked(alerts.reminder_on())
                    .disabled(alerts.sending || alerts.asking.is_some())
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.switch_reminder(*on, cx))),
            ),
        );
        let started = alerts.chat.as_ref().map(|_| {
            let on = alerts.muted.map(|muted| !muted);
            let caption = match on {
                Some(false) => "The meeting chat is muted",
                _ => "Notify me when the meeting starts",
            };
            alert_row(
                ("Meeting started", tr(caption).to_owned()),
                on.unwrap_or(true),
                alerts.sending,
                palette,
                selected_by(
                    "calendar-card-start-alerts",
                    Switch::new("calendar-card-start-alerts")
                        .checked(on.unwrap_or(true))
                        .disabled(alerts.sending || on.is_none())
                        .on_click(cx.listener(|this, on: &bool, _, cx| this.switch_start_alerts(*on, cx))),
                ),
            )
        });
        let scope = alerts.asking.map(|on| Self::reminder_scope(on, palette, cx));
        let notice = alerts.notice.map(|notice| alerts_notice(notice, palette));
        Some(
            div()
                .debug_selector(|| "calendar-card-alerts".to_owned())
                .flex()
                .flex_col()
                .gap_1()
                .child(reminder)
                .children(scope)
                .children(started)
                .children(notice),
        )
    }

    /// "This event" or "All events in the series" for a reminder turned `on` or off, as Teams' calendar asks.
    fn reminder_scope(on: bool, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let choice = |id: &'static str, label: &'static str, series: bool, cx: &mut Context<Self>| {
            selected_by(
                id,
                Button::new(id)
                    .label(tr(label))
                    .outline()
                    .on_click(cx.listener(move |this, _, _, cx| this.set_reminder(on, series, cx))),
            )
        };
        div()
            .debug_selector(|| "calendar-card-reminder-scope".to_owned())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pl(px(26.0))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(palette.muted_foreground))
                    .child(tr("Change the reminder for")),
            )
            .child(choice("calendar-card-reminder-event", "This event", false, cx))
            .child(choice(
                "calendar-card-reminder-series",
                "All events in the series",
                true,
                cx,
            ))
            .child(selected_by(
                "calendar-card-reminder-scope-cancel",
                Button::new("calendar-card-reminder-scope-cancel")
                    .label(tr("Cancel"))
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(alerts) = this.alerts.as_mut() {
                            alerts.asking = None;
                        }
                        cx.notify();
                    })),
            ))
    }

    /// The Reminder switch turned `on` or off: an occurrence asks for its scope first, any other event changes.
    pub fn switch_reminder(&mut self, on: bool, cx: &mut Context<Self>) {
        let series = self
            .card
            .as_ref()
            .is_some_and(|shown| shown.event.kind.recurring() && shown.event.series_master_id.is_some());
        if series {
            if let Some(alerts) = self.alerts.as_mut() {
                alerts.asking = Some(on);
            }
            cx.notify();
            return;
        }
        self.set_reminder(on, false, cx);
    }

    /// Turns the carded event's reminder `on` (Teams' default, 15 minutes before) or off, for its whole series when
    /// `series` (its master's).
    pub fn set_reminder(&mut self, on: bool, series: bool, cx: &mut Context<Self>) {
        let Some(event) = self.card.as_ref().map(|shown| Rc::clone(&shown.event)) else {
            return;
        };
        let Some(alerts) = self.alerts.as_mut().filter(|alerts| alerts.event == event.id) else {
            return;
        };
        alerts.asking = None;
        alerts.sending = true;
        alerts.reminder_sent = true;
        alerts.notice = None;
        let id = if series {
            event.series_master_id.clone().unwrap_or_else(|| event.id.clone())
        } else {
            event.id.clone()
        };
        let minutes = on.then_some(teams_proto::DEFAULT_REMINDER_MINUTES);
        self.trace
            .record(&crate::trace::TraceLine::new("calendar-event", "reminder").kind(if on { "on" } else { "off" }));
        let write = EventWrite::Reminder { id, minutes };
        let touched = write.touched();
        let reply = self.core.write_event(write);
        let carded = event.id.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let written = reply.await.is_ok().then_some(touched);
            let _ = this.update(cx, |view, cx| {
                view.reminder_written(&carded, minutes, written.as_ref(), cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The reminder of the carded event `carded` was set to `minutes` (`written`: what it touched) or wasn't.
    fn reminder_written(
        &mut self,
        carded: &str,
        minutes: Option<u32>,
        written: Option<&teams_core::Touched>,
        cx: &mut Context<Self>,
    ) {
        let reminder = minutes.map_or(EventReminder::Off, EventReminder::Before);
        if let Some(alerts) = self.alerts.as_mut().filter(|alerts| alerts.event == carded) {
            alerts.sending = false;
            if written.is_some() {
                alerts.reminder = reminder;
            } else {
                alerts.reminder_sent = false;
            }
        }
        let Some(touched) = written else {
            self.alerts_say(carded, REMINDER_NOT_CHANGED, cx);
            return;
        };
        if let Some(shown) = self.card.as_mut().filter(|shown| shown.event.id == carded) {
            let mut changed = (*shown.event).clone();
            changed.reminder = reminder;
            shown.event = Rc::new(changed);
        }
        cx.emit(super::CalendarViewEvent::ReminderSet {
            touched: touched.clone(),
            reminder,
        });
        self.written(touched, cx);
        cx.notify();
    }

    /// The Meeting started switch turned `on` or off: the meeting's chat unmuted or muted.
    pub fn switch_start_alerts(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(alerts) = self.alerts.as_mut() else { return };
        let Some(chat) = alerts.chat.clone() else { return };
        alerts.sending = true;
        alerts.notice = None;
        let carded = alerts.event.clone();
        self.trace.record(
            &crate::trace::TraceLine::new("calendar-event", "meeting-started").kind(if on { "on" } else { "off" }),
        );
        let reply = self.core.write_event(EventWrite::StartAlerts { chat, on });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let written = reply.await.is_ok();
            let _ = this.update(cx, |view, cx| view.start_alerts_written(&carded, on, written, cx));
        })
        .detach();
        cx.notify();
    }

    /// The meeting started notification of the carded event `carded` was turned `on` or off (`written`) or wasn't.
    fn start_alerts_written(&mut self, carded: &str, on: bool, written: bool, cx: &mut Context<Self>) {
        if let Some(alerts) = self.alerts.as_mut().filter(|alerts| alerts.event == carded) {
            alerts.sending = false;
            if written {
                alerts.muted = Some(!on);
            }
        }
        if !written {
            self.alerts_say(carded, START_ALERTS_NOT_CHANGED, cx);
        }
        cx.notify();
    }
}

/// The card's `notice` under its switches, wrapped to the card's width.
fn alerts_notice(notice: &'static str, palette: Palette) -> gpui::Div {
    div()
        .debug_selector(|| "calendar-card-alerts-notice".to_owned())
        .px_3()
        .py_2()
        .flex()
        .items_start()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.background))
        .child(
            div()
                .flex_none()
                .pt(px(2.0))
                .child(Glyph::INFO.icon().size(px(16.0)).text_color(rgb(palette.brand))),
        )
        .child(div().flex_1().min_w_0().text_sm().child(tr(notice)))
}

/// One alert's row: its bell (crossed out while it is off), its name, what it does now, and its `control`.
fn alert_row(
    text: (&'static str, String),
    on: bool,
    busy: bool,
    palette: Palette,
    control: impl gpui::IntoElement,
) -> gpui::Div {
    let (name, caption) = text;
    let glyph = if on { Glyph::BELL } else { Glyph::BELL_OFF };
    let caption = div().text_xs().text_color(rgb(palette.muted_foreground)).child(caption);
    div()
        .flex()
        .items_center()
        .gap_2()
        .py_1()
        .child(
            div()
                .flex_none()
                .text_color(rgb(palette.muted_foreground))
                .child(glyph.icon().size(px(16.0))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().text_sm().child(tr(name)))
                .child(if busy { caption.opacity(0.6) } else { caption }),
        )
        .child(control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_is_named_as_teams_names_it() {
        assert_eq!(before(15), "15 minutes before");
        assert_eq!(before(60), "1 hour before");
        assert_eq!(before(120), "2 hours before");
        assert_eq!(before(24 * 60), "1 day before");
        assert_eq!(before(7 * 24 * 60), "1 week before");
        assert_eq!(before(1), "1 minute before");
    }
}
