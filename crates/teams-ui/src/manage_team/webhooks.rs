//! The Apps tab's outgoing webhooks (`docs/protocol/bots.md`, "Outgoing webhooks"), while the account's cloud serves
//! them ([`teams_core::Capabilities::outgoing_webhooks`]): "Upload an app"'s menu with "Create an outgoing webhook" for
//! an owner, and a row per webhook of the team ([`Core::outgoing_webhooks`]) among the apps by name, with its picture,
//! its name and "Outgoing webhook". For an owner, a click on the row of a webhook the server lets the account manage
//! opens its Edit, and its "..." has Remove, which asks first.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AsyncApp, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px, rgb,
};
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use teams_proto::{OUTGOING_WEBHOOK_MAKER, OutgoingWebhook, TeamWrite};
use teams_store::Team;

use super::{ManageTeam, ManageTeamEvent};
use crate::bot_face::{self, BotApp};
use crate::icons::{Glyph, icon_button, selected_by};
use crate::keyboard;
use crate::l10n::{tr, trf};
use crate::shell::menu_row;
use crate::teams_page::{popup_menu, with_popup};
use crate::theme::Palette;

/// A webhook as the tab lists it: its entry and its face (its picture once read).
#[derive(Clone, Debug)]
pub struct ShownWebhook {
    pub hook: OutgoingWebhook,
    pub face: BotApp,
}

impl ManageTeam {
    /// Whether the tab shows the team's outgoing webhooks.
    pub(super) fn webhooks_on(&self) -> bool {
        self.core.capabilities().outgoing_webhooks
    }

    /// Whether Manage team has an Apps tab: for the app catalogue, or for the outgoing webhooks.
    pub(super) fn apps_shown_at_all(&self) -> bool {
        self.core.capabilities().apps || self.webhooks_on()
    }

    /// Reads the team's webhooks, then their pictures.
    pub(super) fn read_webhooks(&mut self, cx: &mut Context<Self>) {
        if !self.webhooks_on() {
            self.webhooks = Some(Vec::new());
            return;
        }
        let core = std::sync::Arc::clone(&self.core);
        let team = self.team.clone();
        self.reading
            .push(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let hooks = core.outgoing_webhooks(team).await.unwrap_or_default();
                let mut shown = Vec::new();
                for hook in hooks {
                    let face = bot_face::with_picture(core.as_ref(), hook.app()).await;
                    shown.push(ShownWebhook { hook, face });
                }
                let _ = this.update(cx, |this, cx| {
                    this.webhooks = Some(shown);
                    cx.notify();
                });
            }));
    }

    /// The team's webhooks, as last read.
    #[must_use]
    pub fn webhooks(&self) -> Vec<OutgoingWebhook> {
        self.webhooks.iter().flatten().map(|shown| shown.hook.clone()).collect()
    }

    fn webhooks_found(&self) -> Vec<ShownWebhook> {
        let query = self.app_query.to_lowercase();
        self.webhooks
            .iter()
            .flatten()
            .filter(|shown| query.is_empty() || shown.hook.name.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// Whether "Upload an app"'s menu is open.
    #[must_use]
    pub fn upload_menu_open(&self) -> bool {
        self.upload_menu
    }

    /// Opens or closes "Upload an app"'s menu.
    pub fn toggle_upload_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.upload_menu = !self.upload_menu;
        self.popup_toggled(self.upload_menu, window, cx);
        cx.notify();
    }

    /// "Upload an app" with its menu, as Teams' Apps tab has it, for an owner of a team that isn't archived: its
    /// "Create an outgoing webhook" opens the dialog. ngteams has no upload of an app to a team, so that row is off.
    pub(super) fn upload_button(&self, team: &Team, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let can = self.webhooks_on() && team.owner && !team.archived && !self.core.read_only();
        if !can {
            return None;
        }
        let menu = self.upload_menu.then(|| self.upload_menu_of(team, palette, cx));
        let face = div()
            .flex()
            .items_center()
            .gap_1()
            .text_color(rgb(palette.brand))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(tr("Upload an app"))
            .child(Glyph::CHEVRON_DOWN.icon().size(px(14.0)));
        Some(
            with_popup(
                selected_by(
                    "manage-upload-app",
                    Button::new("manage-upload-app")
                        .ghost()
                        .child(face)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_upload_menu(window, cx))),
                ),
                menu,
            )
            .into_any_element(),
        )
    }

    fn upload_menu_of(&self, team: &Team, palette: Palette, cx: &mut Context<Self>) -> crate::teams_page::PopupMenu {
        let team = team.clone();
        popup_menu(
            palette,
            cx.listener(|this, _, _, cx| {
                this.upload_menu = false;
                cx.notify();
            }),
        )
        .keyed(self.popup.root(), Self::popup_close(cx))
        .row(
            "manage-upload-app-file",
            menu_row("manage-upload-app-file", palette)
                .cursor_default()
                .opacity(0.5)
                .child(Glyph::UPLOAD_APP.icon().size(px(14.0)))
                .child(tr("Upload an app")),
            palette,
        )
        .row(
            "manage-create-webhook",
            menu_row("manage-create-webhook", palette)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_popups(window, cx);
                    cx.emit(ManageTeamEvent::Webhook(team.clone(), None));
                }))
                .child(Glyph::WEBHOOK.icon().size(px(14.0)))
                .child(tr("Create an outgoing webhook")),
            palette,
        )
    }

    /// A webhook's Remove: asks first.
    pub fn ask_remove_webhook(&mut self, hook: OutgoingWebhook, cx: &mut Context<Self>) {
        self.webhook_menu = None;
        self.removing_webhook = Some(hook);
        cx.notify();
    }

    /// The question's Remove: the webhook off the team, gone from the list at once.
    pub fn remove_webhook(&mut self, cx: &mut Context<Self>) {
        let Some(hook) = self.removing_webhook.take() else {
            return;
        };
        if let Some(listed) = &mut self.webhooks {
            listed.retain(|shown| shown.hook.id != hook.id);
        }
        self.write(
            TeamWrite::RemoveApp {
                team: self.team.clone(),
                app: hook.id,
            },
            "We couldn't remove the outgoing webhook. Please try again.",
            cx,
        );
        cx.notify();
    }

    /// The question's Cancel.
    pub fn keep_webhook(&mut self, cx: &mut Context<Self>) {
        self.removing_webhook = None;
        cx.notify();
    }

    fn webhook_menu_of(
        &self,
        hook: &OutgoingWebhook,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> crate::teams_page::PopupMenu {
        let removed = hook.clone();
        popup_menu(
            palette,
            cx.listener(|this, _, _, cx| {
                this.webhook_menu = None;
                cx.notify();
            }),
        )
        .keyed(self.popup.root(), Self::popup_close(cx))
        .row(
            "manage-webhook-remove",
            menu_row("manage-webhook-remove", palette)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.popup.closed(window, cx);
                    this.ask_remove_webhook(removed.clone(), cx);
                }))
                .child(Glyph::TRASH.icon().size(px(14.0)))
                .child(tr("Remove")),
            palette,
        )
    }

    /// A webhook's picture, name and "Outgoing webhook"; while the account may write it (`can_write`), a click opens its
    /// Edit.
    fn webhook_face(
        at: usize,
        (team, shown): (&Team, &ShownWebhook),
        can_write: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = SharedString::from(format!("manage-webhook-edit-{at}"));
        let selector = key.to_string();
        let face = div()
            .id(key.clone())
            .debug_selector(move || selector)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .child(bot_face::tile(Some(&shown.face), 36.0, palette))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(shown.hook.name.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette.muted_foreground))
                            .truncate()
                            .child(tr(OUTGOING_WEBHOOK_MAKER)),
                    ),
            );
        if !can_write {
            return face.into_any_element();
        }
        let (team, hook) = (team.clone(), shown.hook.clone());
        let opens = face.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
            this.close_popups(window, cx);
            cx.emit(ManageTeamEvent::Webhook(team.clone(), Some(Box::new(hook.clone()))));
        }));
        keyboard::stop(key, opens, palette).into_any_element()
    }

    fn webhook_row(
        &self,
        at: usize,
        (team, shown): (&Team, &ShownWebhook),
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hook = &shown.hook;
        // Create is an owner's, so Edit and Remove are too, also where the server lets members manage.
        let can_write = team.owner && hook.can_manage && !team.archived && !self.core.read_only();
        let menu_open = self.webhook_menu.as_deref() == Some(hook.id.as_str());
        let menu = menu_open.then(|| self.webhook_menu_of(hook, palette, cx));
        let id = hook.id.clone();
        div()
            .debug_selector(move || format!("manage-webhook-{at}"))
            .px_4()
            .py_2p5()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rgb(palette.border))
            .child(Self::webhook_face(at, (team, shown), can_write, palette, cx))
            .when(can_write, |row| {
                row.child(with_popup(
                    selected_by(
                        format!("manage-webhook-more-{at}"),
                        icon_button(
                            SharedString::from(format!("manage-webhook-more-{at}")),
                            Glyph::MORE,
                            "More options",
                        )
                        .small()
                        .ghost()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let open = this.webhook_menu.as_deref() != Some(id.as_str());
                            this.webhook_menu = open.then(|| id.clone());
                            this.popup_toggled(open, window, cx);
                            cx.notify();
                        })),
                    ),
                    menu,
                ))
            })
            .into_any_element()
    }

    /// A row per webhook whose name holds what Find by name holds, with that name.
    pub(super) fn webhook_rows(
        &self,
        team: &Team,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        self.webhooks_found()
            .iter()
            .enumerate()
            .map(|(at, shown)| {
                let row = self.webhook_row(at, (team, shown), palette, cx);
                (shown.hook.name.clone(), row)
            })
            .collect()
    }

    /// The question before a webhook goes.
    pub(super) fn webhook_question(&self, palette: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let hook = self.removing_webhook.as_ref()?;
        Some(
            div()
                .debug_selector(|| "manage-webhook-remove-question".to_owned())
                .mx_6()
                .my_2()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(rgb(palette.border))
                .bg(rgb(palette.surface))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(trf("Remove {0}", &[&hook.name])),
                )
                .child(
                    div()
                        .text_sm()
                        .child(trf("Are you sure you want to remove {0}?", &[&hook.name])),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(selected_by(
                            "manage-webhook-remove-cancel",
                            Button::new("manage-webhook-remove-cancel")
                                .outline()
                                .label(tr("Cancel"))
                                .on_click(cx.listener(|this, _, _, cx| this.keep_webhook(cx))),
                        ))
                        .child(selected_by(
                            "manage-webhook-remove-confirm",
                            Button::new("manage-webhook-remove-confirm")
                                .primary()
                                .label(tr("Remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.remove_webhook(cx))),
                        )),
                ),
        )
    }
}
