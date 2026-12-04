//! Status notifications: a banner when a person the account follows (Teams' "Manage status notifications",
//! `Core::status_follows`) becomes available ([`available_line`]) or goes offline ([`offline_line`]).
//!
//! The follows are read as the notifier starts, after each catch-up and after each follow or unfollow on the settings
//! page ([`super::rules::NotificationRules::follows_changed`]), and the engine is asked to watch their
//! presence. Each change comes from the presence model ([`crate::presence::Presences`]). A person's first known
//! presence (at the start, or after the engine stopped watching them) shows nothing: only a change from a known
//! presence does. The banners follow the options as a message's do ([`super::rules::banners_now`]).

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AsyncApp, Context, Subscription};
use teams_core::Availability;

use super::{BannerPicture, Notice, NoticeKind, Notifier, SOMEONE};
use crate::models::Models;
use crate::people::Shown;
use crate::presence;
use crate::trace::TraceLine;

/// What a banner says of a person who became available.
#[must_use]
pub fn available_line(name: &str) -> String {
    format!("{name} is now available")
}

/// What a banner says of a person who went offline.
#[must_use]
pub fn offline_line(name: &str) -> String {
    format!("{name} appears offline")
}

/// The change of presence that shows a banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusChange {
    Available,
    Offline,
}

/// The change from `before` to `now` that shows a banner, if one does: into Available (from other than Available or
/// idle), or into Offline. A presence not known shows none.
#[must_use]
pub fn change(before: &Availability, now: &Availability) -> Option<StatusChange> {
    let available =
        |availability: &Availability| matches!(availability, Availability::Available | Availability::AvailableIdle);
    match now {
        _ if *before == Availability::Unknown => None,
        Availability::Available if !available(before) => Some(StatusChange::Available),
        Availability::Offline if *before != Availability::Offline => Some(StatusChange::Offline),
        _ => None,
    }
}

/// The followed people and their last known presence.
pub(super) struct StatusWatch {
    followed: HashMap<String, Availability>,
    /// The number of catch-ups when the follows were last read.
    catch_ups: u64,
    /// The number of follow changes on the settings page when the follows were last read.
    changes: u64,
    _presence: Subscription,
    _status: Subscription,
    _changes: Subscription,
}

impl StatusWatch {
    pub(super) fn new(models: &Models, cx: &mut Context<Notifier>) -> Self {
        let presence = cx.observe(&models.presence, |this: &mut Notifier, _, cx| this.presence_moved(cx));
        let status = cx.observe(&models.status, |this: &mut Notifier, status, cx| {
            let catch_ups = status.read(cx).catch_ups;
            if catch_ups != this.status.catch_ups {
                this.status.catch_ups = catch_ups;
                this.read_follows(cx);
            }
        });
        let changes = cx.observe(&models.notifications, |this: &mut Notifier, rules, cx| {
            let changes = rules.read(cx).follows();
            if changes != this.status.changes {
                this.status.changes = changes;
                this.read_follows(cx);
            }
        });
        Self {
            followed: HashMap::new(),
            catch_ups: models.status.read(cx).catch_ups,
            changes: models.notifications.read(cx).follows(),
            _presence: presence,
            _status: status,
            _changes: changes,
        }
    }
}

impl Notifier {
    /// Reads the follows again, and asks the engine to watch the presence of each.
    pub(super) fn read_follows(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let follows = core.status_follows();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let Ok(follows) = follows.await else { return };
            let mris: Vec<String> = follows.into_iter().map(|follow| follow.mri).collect();
            presence::watch(&*core, &mris);
            let _ = this.update(cx, |this, cx| {
                let presences = this.presences.read(cx);
                let mut followed = HashMap::with_capacity(mris.len());
                for mri in mris {
                    let known = this.status.followed.remove(&mri).unwrap_or_else(|| presences.of(&mri));
                    followed.insert(mri, known);
                }
                this.status.followed = followed;
            });
        })
        .detach();
    }

    /// Others' presence changed: each followed person's change from a known presence shows its banner.
    fn presence_moved(&mut self, cx: &mut Context<Self>) {
        let presences = self.presences.read(cx);
        let mut changed = Vec::new();
        for (mri, before) in &mut self.status.followed {
            let now = presences.of(mri);
            if let Some(change) = change(before, &now) {
                changed.push((mri.clone(), change));
            }
            *before = now;
        }
        for (mri, change) in changed {
            self.status_banner(mri, change, cx);
        }
    }

    /// Shows the banner of `mri`'s `change`, while banners may show.
    fn status_banner(&self, mri: String, change: StatusChange, cx: &mut Context<Self>) {
        let Some(server) = self.server.clone().filter(|_| self.banners_on(cx)) else {
            return;
        };
        let dismiss = self.dismiss(cx);
        let person = self.core.person(mri);
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let (name, picture) = match person.await {
                Ok(person) => {
                    let picture = person.picture.clone();
                    let name = Shown::of(person)
                        .name
                        .map_or_else(|| SOMEONE.to_owned(), |name| name.to_string());
                    (name, picture)
                }
                Err(_) => (SOMEONE.to_owned(), None),
            };
            let picture = match picture {
                Some(picture) => {
                    cx.background_executor()
                        .spawn(async move { BannerPicture::of_person(&picture) })
                        .await
                }
                None => None,
            };
            let summary = match change {
                StatusChange::Available => available_line(&name),
                StatusChange::Offline => offline_line(&name),
            };
            let notice = Notice {
                conversation: String::new(),
                kind: NoticeKind::Status,
                summary,
                body: String::new(),
                picture,
                expire: Some(dismiss),
            };
            if server.show(&notice, 0).await.is_ok() {
                let _ = this.update(cx, |this, cx| {
                    this.trace
                        .record(&TraceLine::new("notification", "shown").kind(NoticeKind::Status.name()));
                    this.sound(&notice, false, cx);
                    Self::tell_shown(&notice, cx);
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_presence_that_moves_into_available_or_offline_shows_a_banner() {
        use Availability as A;
        assert_eq!(change(&A::Away, &A::Available), Some(StatusChange::Available));
        assert_eq!(change(&A::Offline, &A::Available), Some(StatusChange::Available));
        assert_eq!(change(&A::Busy, &A::Offline), Some(StatusChange::Offline));
        assert_eq!(change(&A::Unknown, &A::Available), None, "the first read");
        assert_eq!(change(&A::Unknown, &A::Offline), None, "the first read");
        assert_eq!(change(&A::AvailableIdle, &A::Available), None);
        assert_eq!(change(&A::Available, &A::Available), None);
        assert_eq!(change(&A::Available, &A::Busy), None);
        assert_eq!(change(&A::Away, &A::Unknown), None);
        assert_eq!(available_line("Bee"), "Bee is now available");
        assert_eq!(offline_line("Bee"), "Bee appears offline");
    }
}
