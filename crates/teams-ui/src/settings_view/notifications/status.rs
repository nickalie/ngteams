//! "Manage status notifications", the sub-page that Presence's "Manage notifications" opens in the page's place, as
//! Teams draws it: the breadcrumb "Notifications and activity > Manage status notifications" (its first part goes
//! back), then a box with "Add people" (the directory's people search, [`Core::addable_people`]) and the people whose
//! status the account follows ([`Core::status_follows`]), each with their picture, their name from the profile lookups
//! ([`Core::person`]) and an X, "Turn off notifications for <name>".
//!
//! A pick follows the person (`Action::StatusFollow`) and reads the list again; an X takes the person off the list at
//! once (`Action::StatusUnfollow`) and puts them back if that could not be sent.

use std::collections::HashMap;

use gpui::AppContext as _;
use gpui::{
    AnyElement, AsyncApp, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size};
use teams_core::{Action, StatusFollow};
use teams_proto::{Mri, TeamPerson};
use teams_store::OutboxState;

use super::super::{SettingsView, caption};
use crate::icons::{Glyph, icon_button, selected_by};
use crate::people::{Shown, avatar};
use crate::theme::{self, Palette};
use crate::workflow_dialog::owners::starting_with;

/// The sub-page's title, the breadcrumb's last part.
pub const TITLE: &str = "Manage status notifications";
/// What its box says under its title.
pub const DESCRIPTION: &str = "Keep track of someone's status and get notified when they appear available or offline.";
/// How many people the search shows.
const FOUND: usize = 8;

/// Where the list is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Follows {
    Reading,
    Failed,
    Read(Vec<StatusFollow>),
}

/// What the sub-page says last: a follow that went, or one that didn't.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Said {
    Following(SharedString),
    Failed(SharedString),
}

/// The sub-page's state.
pub(crate) struct StatusPage {
    follows: Follows,
    names: HashMap<String, Shown>,
    search: Option<(Entity<InputState>, Subscription)>,
    query: u64,
    found: Option<Vec<TeamPerson>>,
    said: Option<Said>,
}

impl SettingsView {
    /// Opens "Manage status notifications" and reads the list.
    pub fn open_status_page(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_mut() else {
            return;
        };
        page.status = Some(StatusPage {
            follows: Follows::Reading,
            names: HashMap::new(),
            search: None,
            query: 0,
            found: None,
            said: None,
        });
        self.read_follows(cx);
        cx.notify();
    }

    /// Back to the Notifications page.
    pub fn close_status_page(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.notifications.as_mut()
            && page.status.take().is_some()
        {
            cx.notify();
        }
    }

    /// Whether "Manage status notifications" shows.
    #[must_use]
    pub fn shows_status_page(&self) -> bool {
        self.notifications.as_ref().is_some_and(|page| page.status.is_some())
    }

    fn status_mut(&mut self) -> Option<&mut StatusPage> {
        self.notifications.as_mut()?.status.as_mut()
    }

    fn read_follows(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_ref() else {
            return;
        };
        let reply = page.core.status_follows();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = reply.await;
            let _ = this.update(cx, |this, cx| {
                let follows = match answer {
                    Ok(follows) => Follows::Read(follows),
                    Err(error) => {
                        log::info!("the status follows couldn't be read: {error}");
                        Follows::Failed
                    }
                };
                let people: Vec<String> = match &follows {
                    Follows::Read(follows) => follows.iter().map(|follow| follow.mri.clone()).collect(),
                    _ => Vec::new(),
                };
                if let Some(status) = this.status_mut() {
                    status.follows = follows;
                }
                for mri in people {
                    this.look_up(mri, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the profile lookups for `mri`'s name and picture.
    fn look_up(&mut self, mri: String, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_ref() else {
            return;
        };
        let reply = page.core.person(mri.clone());
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            if let Ok(person) = reply.await {
                let _ = this.update(cx, |this, cx| this.looked_up(mri, Shown::of(person), cx));
            }
        })
        .detach();
    }

    fn looked_up(&mut self, mri: String, shown: Shown, cx: &mut Context<Self>) {
        if let Some(status) = self.status_mut() {
            status.names.insert(mri, shown);
            cx.notify();
        }
    }

    /// A follow of `name`'s status went (`went`) or did not.
    fn followed(&mut self, name: SharedString, went: bool, cx: &mut Context<Self>) {
        if let Some(status) = self.status_mut() {
            status.said = Some(if went {
                Said::Following(name)
            } else {
                Said::Failed(name)
            });
        }
        if went {
            self.read_follows(cx);
            self.tell_follows_changed(cx);
        }
        cx.notify();
    }

    /// Tells the account's notifier that the follows changed.
    fn tell_follows_changed(&self, cx: &mut Context<Self>) {
        if let Some(page) = self.notifications.as_ref() {
            page.models.notifications.update(cx, |rules, cx| {
                rules.follows_changed();
                cx.notify();
            });
        }
    }

    /// The end of `follow` at `at` could not be sent: it is back on the list.
    fn unfollow_failed(&mut self, follow: StatusFollow, at: usize, cx: &mut Context<Self>) {
        let Some(status) = self.status_mut() else {
            return;
        };
        let name = Self::follow_name(status, &follow.mri);
        if let Follows::Read(list) = &mut status.follows {
            list.insert(at.min(list.len()), follow);
        }
        status.said = Some(Said::Failed(name));
        cx.notify();
    }

    /// The name shown for `mri`.
    fn follow_name(status: &StatusPage, mri: &str) -> SharedString {
        status
            .names
            .get(mri)
            .and_then(|shown| shown.name.clone())
            .unwrap_or_else(|| SharedString::from(mri.to_owned()))
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_ref() else {
            return;
        };
        let core = std::sync::Arc::clone(&page.core);
        let Some(status) = self.status_mut() else {
            return;
        };
        let Some((input, _)) = &status.search else {
            return;
        };
        let query = input.read(cx).value().trim().to_owned();
        status.query = status.query.wrapping_add(1);
        if query.is_empty() {
            status.found = None;
            cx.notify();
            return;
        }
        let asked = status.query;
        let reply = core.addable_people(query.clone());
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let people = starting_with(reply.await.unwrap_or_default(), &query);
            let _ = this.update(cx, |this, cx| {
                if let Some(status) = this.status_mut()
                    && status.query == asked
                {
                    status.found = Some(people);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Follows `person`'s status.
    fn follow(&mut self, person: TeamPerson, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_ref() else {
            return;
        };
        let reply = page.core.write(Action::StatusFollow {
            mri: Mri::new(&person.mri),
        });
        if let Some(status) = self.status_mut() {
            status.found = None;
            status.said = None;
            if let Some((input, _)) = &status.search {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        let name = SharedString::from(person.name);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let went =
                matches!(reply.await, Ok(row) if !matches!(row.state, OutboxState::Failed | OutboxState::Denied));
            let _ = this.update(cx, |this, cx| this.followed(name, went, cx));
        })
        .detach();
        cx.notify();
    }

    /// Ends the follow of `follow`'s status: off the list at once, back on it if that could not be sent.
    fn unfollow(&mut self, follow: StatusFollow, cx: &mut Context<Self>) {
        let Some(page) = self.notifications.as_ref() else {
            return;
        };
        let reply = page.core.write(Action::StatusUnfollow { follow: follow.clone() });
        let Some(status) = self.status_mut() else {
            return;
        };
        let Follows::Read(list) = &mut status.follows else {
            return;
        };
        let Some(at) = list.iter().position(|kept| kept.contact == follow.contact) else {
            return;
        };
        list.remove(at);
        status.said = None;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let went =
                matches!(reply.await, Ok(row) if !matches!(row.state, OutboxState::Failed | OutboxState::Denied));
            let _ = this.update(cx, |this, cx| {
                if went {
                    this.tell_follows_changed(cx);
                } else {
                    this.unfollow_failed(follow, at, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The sub-page: its breadcrumb and its box.
    pub(super) fn status_page(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let writable = self.notifications.as_ref().is_some_and(|page| !page.core.read_only());
        if writable {
            self.ensure_search(window, cx);
        }
        let Some(status) = self.notifications.as_ref().and_then(|page| page.status.as_ref()) else {
            return Vec::new();
        };
        let search = status
            .search
            .as_ref()
            .map(|(input, _)| input.clone())
            .filter(|_| writable);
        let right = div()
            .w(px(450.0))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_2()
            .children(search.map(|input| Self::search_field(&input, status, palette, cx)))
            .children(said_line(status.said.as_ref(), palette))
            .child(Self::follow_list(status, writable, palette, cx));
        let body = div()
            .debug_selector(|| "status-notifications".to_owned())
            .flex()
            .flex_wrap()
            .gap_4()
            .px_5()
            .py_4()
            .rounded_lg()
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface))
            .child(
                div()
                    .flex_1()
                    .min_w(px(240.0))
                    .flex()
                    .gap_4()
                    .child(Glyph::CONTACT.icon().size(px(18.0)).mt_0p5().flex_none())
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().child(TITLE).child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.muted_foreground))
                                .child(DESCRIPTION),
                        ),
                    ),
            )
            .child(right);
        vec![body.into_any_element()]
    }

    fn ensure_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let needed = self
            .notifications
            .as_ref()
            .and_then(|page| page.status.as_ref())
            .is_some_and(|status| status.search.is_none());
        if !needed {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Add people"));
        let subscription = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.searched(cx);
            }
        });
        if let Some(status) = self.status_mut() {
            status.search = Some((input, subscription));
        }
    }

    fn search_field(
        input: &Entity<InputState>,
        status: &StatusPage,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .w_full()
            .child(selected_by("status-add", Input::new(input)))
            .when_some(status.found.as_ref(), |field, found| {
                field.child(
                    gpui::deferred(
                        div()
                            .absolute()
                            .top(px(40.0))
                            .left_0()
                            .right_0()
                            .child(found_list(found, palette, cx)),
                    )
                    .with_priority(1),
                )
            })
            .into_any_element()
    }

    fn follow_list(status: &StatusPage, writable: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let list = div()
            .debug_selector(|| "status-list".to_owned())
            .flex()
            .flex_col()
            .gap_1();
        match &status.follows {
            Follows::Reading => list
                .child(
                    div()
                        .debug_selector(|| "status-loading".to_owned())
                        .text_sm()
                        .text_color(rgb(palette.muted_foreground))
                        .child("Loading…"),
                )
                .into_any_element(),
            Follows::Failed => list
                .child(
                    caption("status-unread", theme::DANGER)
                        .px_0()
                        .child("The people you follow couldn't be loaded.")
                        .child(selected_by(
                            "status-retry",
                            gpui_component::button::Button::new("status-retry")
                                .label("Try again")
                                .outline()
                                .xsmall()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(status) = this.status_mut() {
                                        status.follows = Follows::Reading;
                                    }
                                    this.read_follows(cx);
                                })),
                        )),
                )
                .into_any_element(),
            Follows::Read(follows) => list
                .children(
                    follows
                        .iter()
                        .map(|follow| Self::follow_row(status, follow, writable, palette, cx)),
                )
                .into_any_element(),
        }
    }

    fn follow_row(
        status: &StatusPage,
        follow: &StatusFollow,
        writable: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = Self::follow_name(status, &follow.mri);
        let picture = status.names.get(&follow.mri).and_then(|shown| shown.picture.clone());
        let id = format!("status-remove-{}", follow.mri);
        let remove = follow.clone();
        let x = writable.then(|| {
            selected_by(
                id.clone(),
                icon_button(
                    SharedString::from(id),
                    Glyph::X,
                    format!("Turn off notifications for {name}"),
                )
                .small()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.unfollow(remove.clone(), cx))),
            )
        });
        let selector = format!("status-person-{}", follow.mri);
        div()
            .debug_selector(move || selector.clone())
            .h(px(40.0))
            .flex()
            .items_center()
            .gap_2()
            .child(avatar(Some(&name), picture.as_ref(), Size::Size(px(32.0))))
            .child(div().flex_1().min_w_0().text_ellipsis().overflow_hidden().child(name))
            .children(x)
            .text_color(rgb(palette.foreground))
            .into_any_element()
    }
}

/// What the sub-page last said, under the search.
fn said_line(said: Option<&Said>, palette: Palette) -> Option<AnyElement> {
    let line = match said? {
        Said::Following(name) => caption("status-followed", palette.foreground)
            .px_0()
            .pb_0()
            .child(
                Glyph::CIRCLE_CHECK
                    .icon()
                    .size(px(14.0))
                    .text_color(rgb(theme::SUCCESS)),
            )
            .child(SharedString::from(format!(
                "You are now following the presence of {name}"
            ))),
        Said::Failed(name) => caption("status-failed", theme::DANGER)
            .px_0()
            .pb_0()
            .child(Glyph::CIRCLE_ALERT.icon().size(px(14.0)))
            .child(SharedString::from(format!(
                "The status notifications for {name} couldn't be changed. Try again."
            ))),
    };
    Some(line.into_any_element())
}

/// The people the search found, each a row that follows them.
fn found_list(found: &[TeamPerson], palette: Palette, cx: &mut Context<SettingsView>) -> AnyElement {
    let list = div()
        .debug_selector(|| "status-found".to_owned())
        .p_1()
        .flex()
        .flex_col()
        .rounded_md()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .shadow_lg()
        .occlude();
    if found.is_empty() {
        return list
            .child(div().px_3().py_2().text_sm().child("No people found."))
            .into_any_element();
    }
    list.children(found.iter().take(FOUND).map(|person| {
        let id: SharedString = format!("status-found-{}", person.mri).into();
        let selector = id.to_string();
        let name = SharedString::from(person.name.clone());
        let picked = person.clone();
        div()
            .debug_selector(move || selector.clone())
            .id(id)
            .px_3()
            .py_1p5()
            .flex()
            .items_center()
            .gap_3()
            .rounded_md()
            .cursor_pointer()
            .hover(move |row| row.bg(rgb(palette.hover)))
            .child(avatar(Some(&name), None, Size::Size(px(32.0))))
            .child(
                div().flex().flex_col().min_w_0().child(name).children(
                    person
                        .email
                        .clone()
                        .map(|email| div().text_xs().text_color(rgb(palette.muted_foreground)).child(email)),
                ),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.follow(picked.clone(), window, cx)))
    }))
    .into_any_element()
}

/// The breadcrumb over the sub-page: its first part goes back to the Notifications page.
pub(crate) fn breadcrumb(palette: Palette, cx: &mut Context<SettingsView>) -> AnyElement {
    let back = div()
        .debug_selector(|| "status-back".to_owned())
        .id("status-back")
        .cursor_pointer()
        .font_weight(gpui::FontWeight::NORMAL)
        .hover(gpui::Styled::underline)
        .child(super::super::Page::Notifications.title())
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_status_page(cx)));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .child(back)
        .child(
            Glyph::CHEVRON_RIGHT
                .icon()
                .size(px(18.0))
                .text_color(rgb(palette.muted_foreground)),
        )
        .child(TITLE)
        .into_any_element()
}
