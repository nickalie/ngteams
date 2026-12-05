//! The line of an app added to a chat, as Teams draws it (seen 2026-12-04, Workflows in a lab group chat): under
//! "<name> added <app> here. Try an action below to see how it works." a button for each search command of the app's
//! message extension (Workflows: "Search"). A button opens its command in the compose box's apps flyout
//! ([`crate::apps_flyout`]), which asks the app as "+" does. The view reads the chat's apps once a line names one, and
//! again for a later line whose app no read so far held.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    AnyElement, App, AsyncApp, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use gpui_component::Sizable as _;
use gpui_component::button::Button;
use teams_proto::chat::{ChatEvent, chat_event};
use teams_proto::{CommandContext, ExtensionCommand};
use teams_store::Message;

use super::{ChatView, MessageItem};
use crate::icons::selected_by;

/// The message type of an app added to a chat.
const APP_ADDED: &str = "ThreadActivity/AddCustomApp";

/// The apps that the chat's lines name, and their search commands once read.
#[derive(Default)]
pub(super) struct AddedApps {
    /// The app that each line names, by the line's message id.
    lines: HashMap<String, String>,
    /// The search commands of the chat's apps, by app id, once read.
    commands: Option<HashMap<String, Vec<ExtensionCommand>>>,
    /// The lines that a read already asked for.
    asked: HashSet<String>,
}

impl AddedApps {
    /// Whether a line that no read asked for names an app that no read so far held.
    fn wants_read(&self) -> bool {
        self.lines.iter().any(|(line, app)| {
            !self.asked.contains(line) && !self.commands.as_ref().is_some_and(|read| read.contains_key(app))
        })
    }
}

/// The search commands of an app's message extension that run in the compose box.
fn search_commands(store: &teams_proto::StoreApp) -> Vec<ExtensionCommand> {
    store
        .definition
        .extension_commands()
        .into_iter()
        .filter(|command| !command.action && command.contexts.contains(&CommandContext::Compose))
        .collect()
}

impl ChatView {
    /// Keeps the app that `message` names when it is an app added to the chat.
    pub(super) fn note_app_added(&mut self, message: &Message) {
        if message.message_type != APP_ADDED {
            return;
        }
        if let Some(ChatEvent::AppAdded(added)) = chat_event(&message.message_type, &message.content)
            && let Some(app) = added.app
        {
            self.added_apps.lines.insert(message.id.clone(), app);
        }
    }

    /// Reads the chat's apps once a line names one, and again for a later line whose app no read so far held (an app
    /// added since), for the lines' buttons.
    pub(super) fn ask_added_apps(&mut self, cx: &mut Context<Self>) {
        if !self.added_apps.wants_read() || !self.core.capabilities().apps {
            return;
        }
        let lines = self.added_apps.lines.keys().cloned();
        self.added_apps.asked.extend(lines);
        let reply = Arc::clone(&self.core).chat_apps(self.conversation.clone());
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let Ok(apps) = reply.await else {
                return;
            };
            let commands = apps.iter().map(|store| (store.app.id.clone(), search_commands(store)));
            // replies may come in any order: an older or smaller one must not remove buttons that a newer one gave
            let _ = this.update(cx, |view, cx| {
                view.added_apps.commands.get_or_insert_default().extend(commands);
                cx.notify();
            });
        })
        .detach();
    }

    /// The buttons under the line `item` of an app added to the chat: one for each search command of the app, while
    /// the compose box offers apps.
    pub(super) fn app_added_actions(&self, item: &MessageItem, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (app, commands) = self.app_added_commands(item, cx)?;
        let buttons = commands.iter().enumerate().map(|(at, command)| {
            let (app, id) = (app.clone(), command.id.clone());
            let selector = format!("app-added-action-{}-{at}", item.id);
            selected_by(
                selector.clone(),
                Button::new(SharedString::from(selector))
                    .label(command.title.clone())
                    .outline()
                    .with_size(gpui_component::Size::Small)
                    .on_click(cx.listener(move |view, _, window, cx| view.open_app_command(&app, &id, window, cx))),
            )
        });
        // under the line's words, past its icon
        Some(
            div()
                .pl(px(super::AVATAR + super::AVATAR_GAP))
                .pb_1()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(buttons)
                .into_any_element(),
        )
    }

    /// The titles of the buttons under an app's added line, as [`Self::app_added_actions`] draws them.
    pub(super) fn app_added_titles(&self, item: &MessageItem, cx: &App) -> Vec<String> {
        self.app_added_commands(item, cx)
            .map(|(_, commands)| commands.iter().map(|command| command.title.clone()).collect())
            .unwrap_or_default()
    }

    /// The app added by the line `item` and its search commands, while the compose box offers apps; `None` when the
    /// line has no buttons.
    fn app_added_commands(&self, item: &MessageItem, cx: &App) -> Option<(&String, &[ExtensionCommand])> {
        let app = self.added_apps.lines.get(&item.id)?;
        let commands = self.added_apps.commands.as_ref()?.get(app)?;
        (!commands.is_empty() && self.compose.read(cx).offers_apps()).then_some((app, commands.as_slice()))
    }

    /// Opens the command `command` of the app `app` in the compose box's apps flyout.
    fn open_app_command(&mut self, app: &str, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.compose
            .update(cx, |compose, cx| compose.open_app_command(app, command, window, cx));
    }
}
