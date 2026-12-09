//! The preview of a link in the box, as Teams' box shows it (`docs/protocol/chat.md`, "A link's preview in the compose
//! box"): once the text's first web link is a link (a space, a new line or a paste made it one), the box asks the
//! engine for its preview ([`Core::link_preview`]) and draws its card under the text, with "Remove URL preview" (×).
//!
//! - **One link**: only the first web link outside a quote, the one `properties.links` names. Another first link
//!   drops the preview read before and reads its own; an answer for a link the box no longer holds is thrown away.
//! - **The send** carries what was read ([`teams_proto::chat::MessageText::with_link_preview`]): the preview, off when
//!   the user removed it. A preview not read yet goes as `{"previewurl": ""}`, as Teams sends one.
//! - **No card** for a page with a title alone, as in Teams; the send still carries that preview.
//! - **An edit** reads no preview: it shows and sends again the one its message was sent with
//!   ([`super::Loaded::link_preview`]), on or off as it was, while its link stays the text's first web link. Another
//!   first link in an edit has no preview.
//! - **Not read**: in an edit, in read-only mode, or for a link the user removed the preview of, until the box is
//!   sent, cleared or its edit called off. Such a link that comes back as the first link is sent with its preview off.
//! - **A removal on its way** of the edited message's preview, from the message's card in any view, turns the edit's
//!   preview off.
//! - **A refused send** gives an edit's preview back as it was sent. A new post's or a reply's preview the user removed
//!   stays off; one left on is read again.
//!
//! [`Core::link_preview`]: crate::bridge::Core::link_preview

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _, Task, div,
};
use gpui_component::Sizable as _;
use teams_proto::UrlPreview;
use teams_proto::chat::{LinkPreview, first_web_link};

use super::Compose;
use crate::editor::convert;
use crate::icons::{Glyph, icon_button, selected_by};
use crate::link_preview::REMOVE_PREVIEW;
use crate::theme::Palette;

/// Where the box's preview stands.
#[derive(Default)]
enum State {
    #[default]
    None,
    /// The read runs while its task is held.
    Reading {
        _read: Task<()>,
    },
    Read(Option<UrlPreview>),
}

/// The preview of the box's first web link.
#[derive(Default)]
pub(super) struct LinkPreviewBox {
    /// The first web link the box holds.
    url: Option<String>,
    state: State,
    /// The links whose preview the user removed, with that preview, until the box is sent, cleared or called off.
    removed: BTreeMap<String, UrlPreview>,
    /// The preview the edited message was sent with.
    edited: Option<UrlPreview>,
}

impl Compose {
    /// The box's first web link changed: its preview is read, and the one of another link is dropped.
    pub(super) fn link_preview_follows_draft(&mut self, cx: &mut Context<Self>) {
        let url = self.first_link(cx);
        if url == self.link_preview.url {
            return;
        }
        self.link_preview.url.clone_from(&url);
        self.link_preview.state = match url {
            Some(url) if self.editing() => match &self.link_preview.edited {
                Some(edited) if edited.url == url => State::Read(Some(edited.clone())),
                _ => State::None,
            },
            Some(url) => match self.link_preview.removed.get(&url) {
                Some(kept) => State::Read(Some(kept.clone())),
                None => State::Reading {
                    _read: self.read_link_preview(url, cx),
                },
            },
            None => State::None,
        };
    }

    /// An edit started with `preview`, the one its message was sent with, and whether it is on: the box shows and sends
    /// it, and reads none.
    pub(super) fn link_preview_of_edit(&mut self, preview: Option<(UrlPreview, bool)>, cx: &mut Context<Self>) {
        self.forget_link_preview();
        if let Some((preview, enabled)) = preview {
            if !enabled {
                self.link_preview.removed.insert(preview.url.clone(), preview.clone());
            }
            self.link_preview.url = Some(preview.url.clone());
            self.link_preview.edited = Some(preview.clone());
            self.link_preview.state = State::Read(Some(preview));
        }
        cx.notify();
    }

    /// A removal of a preview of the edited message is on its way (from another view too): the edit sends it off, so
    /// that it does not turn the preview on again.
    pub(crate) fn edit_link_previews_removed(&mut self, urls: &HashSet<String>, cx: &mut Context<Self>) {
        let Some(edited) = &self.link_preview.edited else {
            return;
        };
        if urls.contains(&edited.url) && !self.link_preview.removed.contains_key(&edited.url) {
            self.link_preview.removed.insert(edited.url.clone(), edited.clone());
            cx.notify();
        }
    }

    /// The preview the edit started with, and whether it is on now.
    pub(super) fn edit_link_preview(&self) -> Option<(UrlPreview, bool)> {
        let edited = self.link_preview.edited.clone()?;
        let enabled = !self.link_preview.removed.contains_key(&edited.url);
        Some((edited, enabled))
    }

    /// The first web link of the text, when the box shows previews: not in read-only mode.
    fn first_link(&self, cx: &Context<Self>) -> Option<String> {
        if self.read_only.is_some() || self.core.read_only() {
            return None;
        }
        let (nodes, _) = convert::to_nodes(self.editor.read(cx).doc());
        first_web_link(&nodes).map(str::to_owned)
    }

    fn read_link_preview(&self, url: String, cx: &mut Context<Self>) -> Task<()> {
        let reply = self.core.link_preview(url.clone());
        cx.spawn(async move |this, cx| {
            let preview = reply.await.ok().flatten().filter(|preview| preview.url == url);
            let _ = this.update(cx, |this, cx| {
                if this.link_preview.url.as_deref() == Some(url.as_str()) {
                    this.link_preview.state = State::Read(preview);
                    cx.notify();
                }
            });
        })
    }

    /// The preview read of the box's first web link, and whether the user left it on: what the send carries.
    pub(super) fn link_preview_to_send(&self) -> Option<(UrlPreview, bool)> {
        let State::Read(Some(preview)) = &self.link_preview.state else {
            return None;
        };
        Some((preview.clone(), !self.link_preview.removed.contains_key(&preview.url)))
    }

    /// The preview whose card the box shows: read, on, and with more than a title.
    #[must_use]
    pub fn shown_link_preview(&self) -> Option<&UrlPreview> {
        match &self.link_preview.state {
            State::Read(Some(preview))
                if preview.has_card() && !self.link_preview.removed.contains_key(&preview.url) =>
            {
                Some(preview)
            }
            _ => None,
        }
    }

    /// Takes the shown preview off: the send carries it turned off, and the link isn't read again until the box is sent,
    /// cleared or called off.
    pub(crate) fn remove_link_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = self.shown_link_preview().cloned() {
            self.link_preview.removed.insert(preview.url.clone(), preview);
            cx.notify();
        }
    }

    /// A refused new post or reply came back with `preview`, the one it was sent with: a preview it sent off stays off.
    pub(super) fn link_preview_given_back(&mut self, preview: Option<(UrlPreview, bool)>, cx: &mut Context<Self>) {
        let Some((preview, false)) = preview else { return };
        self.link_preview.removed.insert(preview.url.clone(), preview);
        // the text given back may not be a change the editor tells
        self.link_preview.url = None;
        self.link_preview_follows_draft(cx);
        cx.notify();
    }

    /// The box emptied: what it read and what the user removed go.
    pub(super) fn forget_link_preview(&mut self) {
        self.link_preview = LinkPreviewBox::default();
    }

    /// The shown preview's card, with its close mark.
    pub(super) fn link_preview_card(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let preview = self.shown_link_preview()?;
        let shown = LinkPreview {
            url: preview.url.clone(),
            site: preview.site(),
            title: preview.title.trim().to_owned(),
            description: preview.description.as_deref().map(str::trim).map(str::to_owned),
            picture: preview.picture.clone(),
            picture_size: None,
        };
        let source = crate::rich_text::PictureSource::new(Arc::clone(&self.core));
        Some(
            div()
                .debug_selector(|| "compose-link-preview".to_owned())
                .relative()
                .w(gpui::px(crate::link_preview::CARD_MAX_WIDTH))
                .max_w_full()
                .child(crate::link_preview::card("compose", shown, Some(source), palette))
                .child(crate::link_preview::close_mark(selected_by(
                    "compose-link-preview-remove",
                    icon_button("compose-link-preview-remove", Glyph::X, REMOVE_PREVIEW)
                        .with_size(gpui_component::Size::Size(gpui::px(crate::link_preview::CLOSE_MARK)))
                        .on_click(cx.listener(|this, _, _, cx| this.remove_link_preview(cx))),
                )))
                .into_any_element(),
        )
    }
}
