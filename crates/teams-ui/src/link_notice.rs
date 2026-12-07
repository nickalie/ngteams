//! What the window says when a Teams link can't be opened: a dialog with the reason and OK, as Teams shows it for a
//! chat the account isn't in ("We can't take you to that message because it's in a chat you're not in."). Teams showed
//! nothing for a channel's link; the client uses the same dialog there, with words of its own.

use gpui::{
    Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    SharedString, Styled as _, Window,
};
use gpui_component::FocusTrapElement as _;
use gpui_component::button::{Button, ButtonVariants as _};

use crate::icons::selected_by;
use crate::l10n::{tr, tr_shared};
use crate::team_dialogs::{TeamDialogEvent, buttons, surface, title};
use crate::theme;

/// Teams' words for a link to a chat, or a message in one, that the account isn't in.
pub const NOT_IN_CHAT: &str = "We can't take you to that message because it's in a chat you're not in.";
/// The client's own words, in the form of [`NOT_IN_CHAT`], for a channel, or a message in one, that the account
/// doesn't see (Teams showed nothing there).
pub const NOT_IN_CHANNEL: &str = "We can't take you to that channel because it's in a team you're not in.";
/// The client's own words for a link naming an organization that no signed-in account is in.
pub const NOT_SIGNED_IN: &str = "You're not signed in to that organization. Add its account first.";

/// The dialog (see the module docs).
pub struct LinkNotice {
    words: SharedString,
    focus: FocusHandle,
}

impl EventEmitter<TeamDialogEvent> for LinkNotice {}

impl LinkNotice {
    /// The dialog that says `words`, the keyboard on it.
    pub fn new(words: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { words, focus }
    }

    /// What it says.
    #[must_use]
    pub fn words(&self) -> &SharedString {
        &self.words
    }
}

impl Render for LinkNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::current(cx);
        surface("link-notice-dialog", palette, window)
            .w(gpui::px(440.0))
            .key_context("TeamDialog")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                    cx.stop_propagation();
                    cx.emit(TeamDialogEvent::Closed);
                }
            }))
            .child(title(tr_shared(self.words.clone())))
            .child(
                buttons().child(selected_by(
                    "link-notice-ok",
                    Button::new("link-notice-ok")
                        .primary()
                        .label(tr("OK"))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(TeamDialogEvent::Closed))),
                )),
            )
            .focus_trap("link-notice-trap", &self.focus)
    }
}
