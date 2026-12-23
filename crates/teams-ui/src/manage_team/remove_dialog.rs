//! The question before an app or an outgoing webhook leaves a team, as Teams asks it: a dialog in the middle of the window,
//! so it is in sight wherever the Apps tab is scrolled. Only its Remove sends anything, through its page ([`ManageTeam`]);
//! Cancel and Escape close it.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, Styled as _, Window, div, px,
};
use gpui_component::FocusTrapElement as _;
use gpui_component::button::{Button, ButtonVariants as _};
use teams_proto::{InstalledApp, OutgoingWebhook};

use super::ManageTeam;
use crate::icons::selected_by;
use crate::l10n::{tr, trf};
use crate::team_dialogs::{TeamDialogEvent, buttons, surface, title};
use crate::theme;

/// What [`RemoveDialog`] takes off the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removal {
    App(InstalledApp),
    Webhook(OutgoingWebhook),
}

impl Removal {
    fn name(&self) -> &str {
        match self {
            Self::App(app) => &app.name,
            Self::Webhook(hook) => &hook.name,
        }
    }

    /// The dialog's, its Cancel's and its Remove's selectors.
    fn selectors(&self) -> [&'static str; 3] {
        match self {
            Self::App(_) => [
                "manage-app-remove-question",
                "manage-app-remove-cancel",
                "manage-app-remove-confirm",
            ],
            Self::Webhook(_) => [
                "manage-webhook-remove-question",
                "manage-webhook-remove-cancel",
                "manage-webhook-remove-confirm",
            ],
        }
    }
}

/// "Remove <name>" (see the module docs).
pub struct RemoveDialog {
    page: Entity<ManageTeam>,
    removal: Removal,
    focus: FocusHandle,
}

impl EventEmitter<TeamDialogEvent> for RemoveDialog {}

impl RemoveDialog {
    /// The question about `removal` on the team of `page`. The keyboard goes to it with [`Self::focus`], after the shell
    /// kept what opened it.
    pub fn new(page: Entity<ManageTeam>, removal: Removal, cx: &mut Context<Self>) -> Self {
        Self {
            page,
            removal,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// Remove: the page takes it off the team, and the dialog closes.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        self.page.update(cx, |page, cx| match &self.removal {
            Removal::App(app) => page.remove_app(app, cx),
            Removal::Webhook(hook) => page.remove_webhook(hook, cx),
        });
        cx.emit(TeamDialogEvent::Removed);
    }
}

impl Render for RemoveDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::current(cx);
        let name = self.removal.name();
        let [question, cancel, confirm] = self.removal.selectors();
        surface(question, palette, window)
            .w(px(420.0))
            .key_context("TeamDialog")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(TeamDialogEvent::Closed);
                }
            }))
            .child(title(trf("Remove {0}", &[&name])))
            .child(
                div()
                    .text_sm()
                    .child(trf("Are you sure you want to remove {0}?", &[&name])),
            )
            .child(
                buttons()
                    .child(selected_by(
                        cancel,
                        Button::new(cancel)
                            .outline()
                            .label(tr("Cancel"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(TeamDialogEvent::Closed))),
                    ))
                    .child(selected_by(
                        confirm,
                        Button::new(confirm)
                            .primary()
                            .label(tr("Remove"))
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    )),
            )
            .focus_trap("manage-remove-trap", &self.focus)
    }
}
