//! The Notifications page as Teams' "Notifications and activity" (`docs/protocol/notification-settings.md`): General
//! (Mute all, Sound, Display, Missed activity emails), Chats and channels, Meetings, Presence and Calendar, laid out
//! as Teams lays them out ([`sections`]), then the app's own reminders and sounds under their own heading.
//!
//! - **The values** are the account's, kept on the server: the engine's copy ([`Core::notification_settings`]), read
//!   when the page first shows, and each later copy the engine tells ([`FeedEvent::NotificationSettings`]). While the
//!   read runs the page says so; a read that failed is said in a warning box with "Try again".
//! - **A change** goes to the engine as `Action::NotificationSetting` and shows at once. A change the outbox could not
//!   send goes back to the server's value, and a line says so. A change still on its way stays shown.
//! - **Dismiss time, position and size** are this computer's, as Teams keeps them, in the settings file.
//! - **Presence**'s "Manage notifications" opens the status notifications ([`status`]).

use std::sync::Arc;

use gpui::{
    AnyElement, App, AsyncApp, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Subscription, WeakEntity, Window, div, px, rgb,
};
use gpui_component::Sizable as _;
use teams_core::Action;
use teams_proto::{NotificationChange, NotificationSettings};
use teams_store::OutboxState;

use super::{SettingsView, caption, group, row, warning_box};
use crate::bridge::Core;
use crate::icons::Glyph;
use crate::l10n::tr;
use crate::models::{FeedEvent, Models};
use crate::settings::Settings;
use crate::theme::{self, Palette};

pub(super) mod controls;
mod sections;
mod shown;
pub(crate) mod status;

/// What the page says when a change could not be saved.
pub const CHANGE_FAILED: &str = "Your change couldn't be saved, so the setting is back as it was. Try again.";
/// What the page says while the values are read.
pub const LOADING: &str = "Loading your notification settings…";
/// What the page says when they could not be read.
pub const UNREAD: &str = "Your notification settings couldn't be loaded. Check your connection, then try again.";
/// What the page says in read-only mode.
pub const READ_ONLY: &str = "This app is read-only: you can see your notification settings, but not change them.";

/// Where the read of the values is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadState {
    /// Not asked yet: the page asks as it first shows.
    Waiting,
    Reading,
    Failed,
    Read,
}

/// A change shown before the server took it.
struct Pending {
    token: u64,
    /// The outbox row, once the engine made it.
    row: Option<i64>,
    change: NotificationChange,
}

/// The page's state (see the module docs).
pub(crate) struct TeamsNotifications {
    pub(crate) core: Arc<dyn Core>,
    pub(crate) models: Models,
    pub(crate) read: ReadState,
    server: NotificationSettings,
    pending: Vec<Pending>,
    next: u64,
    problem: bool,
    /// The status notifications, while they show in the page's place.
    pub(crate) status: Option<status::StatusPage>,
    _feed: Subscription,
    _outbox: Subscription,
}

impl TeamsNotifications {
    pub(crate) fn new(core: Arc<dyn Core>, models: &Models, cx: &mut Context<SettingsView>) -> Self {
        let feed = cx.subscribe(&models.feed, |this: &mut SettingsView, _, event, cx| {
            if let FeedEvent::NotificationSettings(settings) = event {
                this.notification_settings_told((**settings).clone(), cx);
            }
        });
        let outbox = cx.observe(&models.chats, |this: &mut SettingsView, _, cx| {
            this.notification_rows_moved(cx);
        });
        Self {
            core,
            models: models.clone(),
            read: ReadState::Waiting,
            server: NotificationSettings::default(),
            pending: Vec::new(),
            next: 0,
            problem: false,
            status: None,
            _feed: feed,
            _outbox: outbox,
        }
    }

    /// The values the page shows: the server's, each change on its way made on them.
    pub(crate) fn shown(&self) -> NotificationSettings {
        self.pending.iter().fold(self.server.clone(), |settings, pending| {
            shown::with(settings, pending.change)
        })
    }
}

impl SettingsView {
    /// The view showing the account's Teams notification settings through `core`, and following the engine's later
    /// copies on `models`' feed.
    #[must_use]
    pub fn with_core(mut self, core: Arc<dyn Core>, models: &Models, cx: &mut Context<Self>) -> Self {
        self.notifications = Some(TeamsNotifications::new(core, models, cx));
        self
    }

    /// The Teams notification values the page shows now, once read.
    #[must_use]
    pub fn shown_notification_settings(&self) -> Option<NotificationSettings> {
        let page = self.notifications.as_ref()?;
        (page.read == ReadState::Read).then(|| page.shown())
    }

    /// Reads the values (again).
    fn read_notification_settings(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_mut() else {
            return;
        };
        page.read = ReadState::Reading;
        let reply = page.core.notification_settings();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = reply.await;
            let _ = this.update(cx, |this, cx| {
                let Some(page) = this.notifications.as_mut() else {
                    return;
                };
                match answer {
                    Ok(settings) => {
                        page.server = settings;
                        page.read = ReadState::Read;
                    }
                    Err(error) => {
                        log::info!("the notification settings page couldn't read them: {error}");
                        page.read = ReadState::Failed;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The engine told a new copy of the values.
    fn notification_settings_told(&mut self, settings: NotificationSettings, cx: &mut Context<Self>) {
        if let Some(page) = self.notifications.as_mut() {
            page.server = settings;
            page.read = ReadState::Read;
            cx.notify();
        }
    }

    /// Sets one option: shown at once, written through the outbox.
    pub fn change_notification(&mut self, change: NotificationChange, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_mut() else {
            return;
        };
        if page.core.read_only() || page.read != ReadState::Read {
            return;
        }
        page.next += 1;
        let token = page.next;
        page.pending.push(Pending {
            token,
            row: None,
            change,
        });
        page.problem = false;
        let reply = page.core.write(Action::NotificationSetting { change });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = reply.await;
            let _ = this.update(cx, |this, cx| {
                let state = match &answer {
                    Ok(row) => Some((row.id, row.state)),
                    Err(error) => {
                        log::info!("a notification setting couldn't be written: {error}");
                        None
                    }
                };
                this.notification_write_answered(token, state, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The engine answered change `token`'s write with its row (`None`: refused).
    fn notification_write_answered(&mut self, token: u64, row: Option<(i64, OutboxState)>, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_mut() else {
            return;
        };
        let Some(at) = page.pending.iter().position(|pending| pending.token == token) else {
            return;
        };
        if let Some((id, state)) = row {
            page.pending[at].row = Some(id);
            Self::settle(page, at, state);
        } else {
            page.pending.remove(at);
            page.problem = true;
        }
        cx.notify();
    }

    /// Change `at`'s row is in `state`: sent, it is the server's value; refused, it goes.
    fn settle(page: &mut TeamsNotifications, at: usize, state: OutboxState) {
        match state {
            OutboxState::Sent => {
                let pending = page.pending.remove(at);
                page.server = shown::with(page.server.clone(), pending.change);
            }
            OutboxState::Failed | OutboxState::Denied => {
                page.pending.remove(at);
                page.problem = true;
            }
            OutboxState::Pending | OutboxState::Sending => {}
        }
    }

    /// The outbox told rows: each change whose row settled is the server's, or goes back.
    fn notification_rows_moved(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_mut() else {
            return;
        };
        let chats = page.models.chats.clone();
        let settled: Vec<(u64, OutboxState)> = page
            .pending
            .iter()
            .filter_map(|pending| {
                let state = chats.read(cx).outbox_row(pending.row?)?.state;
                Some((pending.token, state))
            })
            .collect();
        let mut moved = false;
        for (token, state) in settled {
            if let Some(at) = page.pending.iter().position(|pending| pending.token == token) {
                let before = page.pending.len();
                Self::settle(page, at, state);
                moved |= page.pending.len() != before;
            }
        }
        if moved {
            cx.notify();
        }
    }

    /// The Notifications page's boxes: Teams' sections (or what keeps them), then the app's own.
    pub(super) fn notifications(
        &mut self,
        settings: &Settings,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.notifications.as_ref().is_some_and(|page| page.status.is_some()) {
            return self.status_page(palette, window, cx);
        }
        let mut boxes = match self.notifications.as_ref().map(|page| page.read) {
            None => Vec::new(),
            Some(ReadState::Waiting) => {
                self.read_notification_settings(cx);
                vec![loading(palette)]
            }
            Some(ReadState::Reading) => vec![loading(palette)],
            Some(ReadState::Failed) => vec![unread(cx)],
            Some(ReadState::Read) => self.teams_sections(settings, palette, cx),
        };
        boxes.extend(self.own_notifications(settings, palette, cx));
        boxes
    }

    /// The app's own: meeting reminders, then the sounds of its sound packs.
    fn own_notifications(&self, settings: &Settings, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut boxes = vec![
            div()
                .pt_4()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(tr("More in this app"))
                .into_any_element(),
            group(
                Some("Reminders"),
                vec![row(
                    "Meeting reminders",
                    Some(
                        "A reminder with Join before a meeting on your calendar starts, at the meeting's reminder time.",
                    ),
                    self.switch("meeting-reminders", settings.meeting_reminders, |settings, on| {
                        settings.meeting_reminders = on;
                    }),
                    palette,
                )],
                palette,
            ),
        ];
        boxes.extend(self.sound_groups(settings, palette, cx));
        boxes
    }

    /// Whether the page's controls write: the values are read and the app is not read-only.
    pub(crate) fn notifications_writable(&self) -> bool {
        self.notifications
            .as_ref()
            .is_some_and(|page| page.read == ReadState::Read && !page.core.read_only())
    }

    /// The line under the page's top that says a change went back, or that the app is read-only.
    fn notification_problem(&self, palette: Palette) -> Option<AnyElement> {
        let page = self.notifications.as_ref()?;
        if page.core.read_only() {
            return Some(
                caption("notifications-read-only", palette.muted_foreground)
                    .px_0()
                    .child(Glyph::LOCK.icon().size(px(14.0)))
                    .child(tr(READ_ONLY))
                    .into_any_element(),
            );
        }
        page.problem.then(|| {
            caption("notifications-change-failed", theme::DANGER)
                .px_0()
                .child(Glyph::CIRCLE_ALERT.icon().size(px(14.0)))
                .child(tr(CHANGE_FAILED))
                .into_any_element()
        })
    }
}

/// What the page shows while the values are read.
fn loading(palette: Palette) -> AnyElement {
    div()
        .debug_selector(|| "notifications-loading".to_owned())
        .flex()
        .items_center()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.surface))
        .text_color(rgb(palette.muted_foreground))
        .child(Glyph::LOADING.icon().size(px(16.0)))
        .child(SharedString::from(tr(LOADING)))
        .into_any_element()
}

/// The warning box of a read that failed, with "Try again".
fn unread(cx: &mut Context<SettingsView>) -> AnyElement {
    let retry = cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.read_notification_settings(cx));
    warning_box(
        "notifications-unread",
        [
            div().child(tr(UNREAD)).into_any_element(),
            div()
                .pt_1()
                .child(crate::icons::selected_by(
                    "notifications-retry",
                    gpui_component::button::Button::new("notifications-retry")
                        .label(tr("Try again"))
                        .outline()
                        .small()
                        .on_click(retry),
                ))
                .into_any_element(),
        ],
    )
}

/// Does `apply` on the settings view `view`, if it is still there.
pub(crate) fn on_view(
    view: &WeakEntity<SettingsView>,
    apply: impl Fn(&mut SettingsView, &mut Context<SettingsView>) + 'static,
) -> super::Apply {
    let view = view.clone();
    std::rc::Rc::new(move |cx: &mut App| {
        let _ = view.update(cx, |view, cx| apply(view, cx));
    })
}
