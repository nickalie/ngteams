//! Pictures in the editor, as Teams' message box takes them: a paste (Ctrl+V, the context menu's Paste) of a picture on
//! the clipboard (a screenshot, a browser's "Copy image") or of picture files a file manager copied puts each picture
//! in the box where the cursor is, a block of its own ([`Kind::Picture`]), drawn as a thumbnail with a Remove button.
//!
//! - **What a paste takes** ([`Pasted::of`]): the editor's own rich text first (a copy within the app); then the files a
//!   file manager copied (`text/uri-list`), their pictures put in the box and any other file handed to the owner
//!   ([`EditorEvent::Files`]) to attach; then a picture, unless text of its own comes with it (a spreadsheet's cells
//!   offer their picture beside their text, and their text is pasted); then text, as before. Ctrl+Shift+V pastes the
//!   text alone. An editor that takes no pictures ([`Editor::set_takes_pictures`], the event form's) pastes text only.
//! - **Sending** is its owner's: each picture put in the box is told ([`EditorEvent::Picture`]) and its owner sends it
//!   (`crate::compose`: the media service, readable by the chat alone) and says how that went
//!   ([`Editor::set_picture_state`]). The message names a sent picture ([`Editor::picture_node`]); a box whose pictures
//!   aren't all sent waits ([`Editor::pictures_ready`]).
//! - **A sticker** ([`Picture::sticker`], the compose box's picker's) is such a picture, shown at its sticker's size and
//!   named by the message as Teams names a sticker: the `readonly` element of itemtype Sticker around its `<img>`,
//!   labelled ([`teams_proto::chat::Sticker`]). One of Teams' own ([`Picture::teams_sticker`]) is already on Teams'
//!   sticker CDN: it is not sent, and the message names it at its address there, as Teams' box does.
//! - A picture's bytes stay in the editor while it lives, so undo brings a removed picture back as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyElement, ClipboardEntry, ClipboardItem, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    RenderImage, SharedString, Styled as _, div, img, px, rgb,
};
use gpui_component::Sizable as _;
use teams_proto::{PastedFormat, PastedPicture};

use super::doc::{Block, Kind, Selection};
use super::{Editor, EditorEvent, Step};
use crate::icons::{Glyph, icon_button, selected_by};
use crate::theme::Palette;

/// The largest picture file a paste reads, in bytes.
const MAX_FILE: u64 = teams_proto::MAX_SENT_PICTURE as u64;

/// How a picture's send stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PictureState {
    /// Being sent to the media service.
    Sending,
    /// Sent: the media service's object it is in.
    Sent(String),
    /// One of Teams' own stickers, never sent: its address on Teams' sticker CDN.
    Hosted(String),
    /// Not sent, and why; Retry sends it again.
    Failed(SharedString),
}

/// A picture in the editor: its bytes, as drawn, and how its send stands.
#[derive(Clone)]
pub struct Picture {
    pub bytes: Arc<PastedPicture>,
    pub image: Arc<RenderImage>,
    /// Its size in pixels.
    pub own: (u32, u32),
    /// The size it is shown at, in CSS pixels: its pixels' size over the screen's scale, as a browser gives a pasted
    /// picture (a dense screen's screenshot half its pixels' size).
    pub given: (u32, u32),
    pub state: PictureState,
    /// The label of a sticker; `None` for a picture.
    pub sticker: Option<SharedString>,
    /// The words of a sticker's picture (its `alt`), when they aren't its label.
    pub alt: Option<SharedString>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("bytes", &self.bytes)
            .field("own", &self.own)
            .field("given", &self.given)
            .field("state", &self.state)
            .field("sticker", &self.sticker)
            .finish_non_exhaustive()
    }
}

impl Picture {
    /// The picture `bytes` hold (a PNG, JPEG, GIF or WebP picture, by their signature) on a screen of `scale`; `None`
    /// when they hold none, it doesn't decode, or it exceeds [`crate::inline::decode`]'s source limits.
    #[must_use]
    pub fn of(bytes: Vec<u8>, scale: f32) -> Option<Self> {
        let format = PastedFormat::sniff(&bytes)?;
        let bytes = Arc::new(PastedPicture { format, bytes });
        let (image, own) = crate::inline::decode(&bytes)?;
        let scale = if scale.is_finite() && scale >= 1.0 { scale } else { 1.0 };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "a picture's side is at most 16384 pixels, and positive"
        )]
        let given = (
            ((own.0 as f32 / scale).round() as u32).max(1),
            ((own.1 as f32 / scale).round() as u32).max(1),
        );
        Some(Self {
            bytes,
            image: Arc::new(image),
            own,
            given,
            state: PictureState::Sending,
            sticker: None,
            alt: None,
        })
    }

    /// A sticker: its picture `bytes` (a PNG or GIF), shown at `shown` CSS pixels, labelled `label`.
    #[must_use]
    pub fn sticker(bytes: teams_proto::PastedPicture, shown: (u32, u32), label: &str) -> Option<Self> {
        let mut picture = Self::of(bytes.bytes, 1.0)?;
        picture.given = (shown.0.max(1), shown.1.max(1));
        picture.sticker = Some(SharedString::from(label.to_owned()));
        Some(picture)
    }

    /// One of Teams' stickers with its caption drawn in ("Edit sticker"): its picture `bytes` (a PNG), shown at `shown`
    /// CSS pixels, labelled by its caption `label`, its picture's words "Sticker image, <caption>" as Teams' box
    /// gives them. It is sent to the media service as a picture is.
    #[must_use]
    pub fn captioned(bytes: teams_proto::PastedPicture, shown: (u32, u32), label: &str) -> Option<Self> {
        let mut picture = Self::sticker(bytes, shown, label)?;
        picture.alt = Some(SharedString::from(format!("Sticker image, {label}")));
        Some(picture)
    }

    /// One of Teams' own stickers: its picture `bytes` as read from `src`, its address on Teams' sticker CDN, shown at
    /// Teams' sticker size, labelled `label`. `None` when the bytes hold no picture or `src` is off that CDN.
    #[must_use]
    pub fn teams_sticker(bytes: teams_proto::PastedPicture, src: &str, label: &str) -> Option<Self> {
        teams_proto::StickerPicture::of(src)?;
        let mut picture = Self::sticker(bytes, crate::stickers::teams::SHOWN, label)?;
        picture.state = PictureState::Hosted(src.to_owned());
        Some(picture)
    }

    /// The picture a local file holds, read when it is a file of at most [`MAX_FILE`] bytes.
    #[must_use]
    pub fn of_file(path: &Path, scale: f32) -> Option<Self> {
        let metadata = path.metadata().ok()?;
        if !metadata.is_file() || metadata.len() > MAX_FILE {
            return None;
        }
        Self::of(std::fs::read(path).ok()?, scale)
    }
}

/// What a paste takes from the clipboard (see the module docs).
#[derive(Debug, Default)]
pub struct Pasted {
    /// Pictures to put in the box, in order.
    pub pictures: Vec<Picture>,
    /// Files that aren't pictures, for the owner to attach.
    pub files: Vec<PathBuf>,
}

impl Pasted {
    /// The pictures and files a paste of `item` takes; `None` when it pastes text (or nothing).
    #[must_use]
    pub fn of(item: &ClipboardItem, scale: f32) -> Option<Self> {
        let mut string = None;
        let mut image = None;
        let mut paths = None;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::String(text) => string = string.or(Some(text)),
                ClipboardEntry::Image(picture) => image = image.or(Some(picture)),
                ClipboardEntry::ExternalPaths(files) => paths = paths.or(Some(files)),
            }
        }
        if string
            .and_then(|text| text.metadata.as_deref())
            .is_some_and(super::input::is_own_rich_text)
        {
            return None;
        }
        if let Some(paths) = paths {
            let mut pasted = Self::default();
            for path in paths.paths() {
                match Picture::of_file(path, scale) {
                    Some(picture) => pasted.pictures.push(picture),
                    None => pasted.files.push(path.clone()),
                }
            }
            return Some(pasted);
        }
        let image = image?;
        // text of its own beside the picture (cells, a document's selection) is what is pasted
        if string.is_some_and(|text| has_own_text(&text.text)) {
            return None;
        }
        Some(Self {
            pictures: vec![Picture::of(image.bytes.clone(), scale)?],
            files: Vec::new(),
        })
    }
}

/// Whether text offered beside a picture says more than the picture: neither blank nor just an address (a browser's
/// "Copy image" offers the picture with its HTML, and some offer its address as text).
fn has_own_text(text: &str) -> bool {
    let text = text.trim();
    let address = ["http://", "https://", "file://", "data:"]
        .iter()
        .any(|scheme| text.starts_with(scheme));
    !text.is_empty() && (text.contains(char::is_whitespace) || !address)
}

impl Editor {
    /// Whether a paste may put pictures in the box (see the module docs); off until its owner can send them.
    pub fn set_takes_pictures(&mut self, takes: bool) {
        self.takes_pictures = takes;
    }

    #[must_use]
    pub fn takes_pictures(&self) -> bool {
        self.takes_pictures
    }

    /// Whether a picture may go in at the cursor: the box takes pictures and the cursor isn't in a code block.
    #[must_use]
    pub fn takes_picture_here(&self) -> bool {
        self.takes_pictures && self.block_kind() != Kind::Code
    }

    /// Pastes the clipboard's pictures and files, if it pastes those (see the module docs); whether it did.
    pub(super) fn paste_pictures(&mut self, item: &ClipboardItem, scale: f32, cx: &mut Context<Self>) -> bool {
        if !self.takes_picture_here() {
            return false;
        }
        let Some(pasted) = Pasted::of(item, scale) else {
            return false;
        };
        for picture in pasted.pictures {
            self.insert_picture(picture, cx);
        }
        if !pasted.files.is_empty() {
            cx.emit(EditorEvent::Files(pasted.files));
        }
        true
    }

    /// Puts `picture` in the box at the cursor, in place of the selection, and tells the owner to send it (one of Teams'
    /// stickers is there already); its id.
    pub fn insert_picture(&mut self, picture: Picture, cx: &mut Context<Self>) -> u64 {
        self.place_picture(picture, true, cx)
    }

    /// Puts `picture` in the box after the selection, which stays as text: a picture that arrives late must not
    /// replace what the user selected since; its id.
    pub fn insert_picture_after_selection(&mut self, picture: Picture, cx: &mut Context<Self>) -> u64 {
        self.place_picture(picture, false, cx)
    }

    fn place_picture(&mut self, mut picture: Picture, replace: bool, cx: &mut Context<Self>) -> u64 {
        self.next_picture += 1;
        let id = self.next_picture;
        let hosted = matches!(picture.state, PictureState::Hosted(_));
        if !hosted {
            picture.state = PictureState::Sending;
        }
        self.pictures.insert(id, picture);
        self.edit(Step::Other, cx, move |doc, selection| {
            let (start, end) = selection.range();
            let at = if replace { doc.delete(start, end) } else { end };
            Selection::caret(doc.insert_fragment(at, vec![Block::new(Kind::Picture(id), 0, Vec::new())]))
        });
        if !hosted {
            cx.emit(EditorEvent::Picture(id));
        }
        id
    }

    /// Takes `doc`, the draft of another box of the same chat, with `pictures`, the pictures of its blocks by their
    /// ids there: after what the editor holds. This is a load, not an edit ([`Editor::set_doc`]), and the owner gets no
    /// event. Gives the pictures still being sent, each as its id there and its new id here: their answers come here.
    pub fn take_doc(
        &mut self,
        mut doc: super::doc::Doc,
        pictures: Vec<(u64, Picture)>,
        cx: &mut Context<Self>,
    ) -> Vec<(u64, u64)> {
        let mut sending = Vec::new();
        let mut ids = std::collections::HashMap::new();
        for (old, picture) in pictures {
            self.next_picture += 1;
            if picture.state == PictureState::Sending {
                sending.push((old, self.next_picture));
            }
            self.pictures.insert(self.next_picture, picture);
            ids.insert(old, self.next_picture);
        }
        doc.blocks.retain_mut(|block| match block.kind {
            Kind::Picture(old) => ids.get(&old).is_some_and(|id| {
                block.kind = Kind::Picture(*id);
                true
            }),
            _ => true,
        });
        if doc.blocks.is_empty() {
            return sending;
        }
        if !self.is_empty() {
            let held = std::mem::take(&mut self.doc.blocks);
            doc.blocks.splice(0..0, held);
        }
        self.set_doc(doc, cx);
        sending
    }

    /// Picture `id`, while the editor keeps it.
    #[must_use]
    pub fn picture(&self, id: u64) -> Option<&Picture> {
        self.pictures.get(&id)
    }

    /// Says how picture `id`'s send went.
    pub fn set_picture_state(&mut self, id: u64, state: PictureState, cx: &mut Context<Self>) {
        if let Some(picture) = self.pictures.get_mut(&id) {
            picture.state = state;
            cx.notify();
        }
    }

    /// The pictures the box shows, in order.
    #[must_use]
    pub fn shown_pictures(&self) -> Vec<u64> {
        self.doc
            .blocks
            .iter()
            .filter_map(|block| match block.kind {
                Kind::Picture(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    /// Whether every picture the box shows is sent.
    #[must_use]
    pub fn pictures_ready(&self) -> bool {
        self.shown_pictures().into_iter().all(|id| {
            self.pictures
                .get(&id)
                .is_some_and(|picture| matches!(picture.state, PictureState::Sent(_) | PictureState::Hosted(_)))
        })
    }

    /// The message's picture for picture `id`, once it is sent: its `<img>`, or a sticker's element around it.
    #[must_use]
    pub fn picture_node(&self, id: u64) -> Option<teams_proto::chat::Node> {
        let picture = self.pictures.get(&id)?;
        let object = match &picture.state {
            PictureState::Sent(object) => object,
            PictureState::Hosted(src) => {
                let label = picture.sticker.as_deref().unwrap_or_default();
                return teams_proto::chat::Sticker::of_teams(src, picture.given, label)
                    .map(teams_proto::chat::Node::Sticker);
            }
            PictureState::Sending | PictureState::Failed(_) => return None,
        };
        let image = teams_proto::sent_picture(object, picture.given)?;
        Some(match &picture.sticker {
            Some(label) => teams_proto::chat::Node::Sticker(teams_proto::chat::Sticker {
                image: teams_proto::chat::Image {
                    alt: Some(picture.alt.as_ref().unwrap_or(label).to_string()),
                    ..image
                },
                label: Some(label.to_string()),
            }),
            None => teams_proto::chat::Node::Image(image),
        })
    }

    /// Takes picture `id` out of the box (an edit: undo brings it back).
    pub fn remove_picture(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.doc.blocks.iter().position(|block| block.kind == Kind::Picture(id)) else {
            return;
        };
        self.edit(Step::Other, cx, move |doc, _| {
            doc.blocks.remove(index);
            if doc.blocks.is_empty() {
                doc.blocks.push(Block::default());
            }
            let at = index.min(doc.blocks.len() - 1);
            Selection::caret(super::doc::Pos::new(at, 0))
        });
    }
}

/// A picture's frame's corners' radius in the box, as a message's picture's.
const FRAME_RADIUS: f32 = 6.0;

impl Editor {
    /// Block `index`'s row when it is picture `id`: its thumbnail as Teams' box shows a pasted picture (sized as a
    /// message's picture is, [`crate::inline::Shape`]), a Remove button over its corner, how its send stands, and the
    /// block's empty text after it (where the cursor stands beside the picture).
    pub(super) fn picture_row(
        &self,
        index: usize,
        id: u64,
        palette: Palette,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = self.block_text(index, palette, focused, cx);
        let frame = self.pictures.get(&id).map(|picture| {
            // as wide as the box was on the last frame lets it be, as a message's picture is in its bubble
            let room = Some(self.scroll.bounds().size.width).filter(|width| *width > px(0.0));
            Self::thumbnail(id, picture, room, palette, cx)
        });
        div()
            .w_full()
            .flex()
            .items_end()
            .py_1()
            .children(frame)
            .child(div().flex_1().min_w_0().child(text))
            .into_any_element()
    }

    fn thumbnail(
        id: u64,
        picture: &Picture,
        room: Option<gpui::Pixels>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shape = crate::inline::Shape::of(picture.given, picture.own, room);
        let outer = shape.outer();
        let tip = if picture.sticker.is_some() {
            "Remove sticker"
        } else {
            "Remove picture"
        };
        let remove = selected_by(
            format!("editor-picture-remove-{id}"),
            icon_button(("editor-picture-remove", id), Glyph::X, tip)
                .xsmall()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.remove_picture(id, cx);
                    this.focus(window, cx);
                })),
        );
        let status = Self::picture_status(id, &picture.state, palette, cx);
        div()
            .debug_selector(move || format!("editor-picture-{id}"))
            .relative()
            .flex_none()
            .w(outer.width)
            .h(outer.height)
            .max_w_full()
            .border_1()
            .border_color(rgb(palette.border))
            .rounded(px(FRAME_RADIUS))
            .bg(rgb(palette.background))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(
                img(Arc::clone(&picture.image))
                    .w(shape.image.width)
                    .h(shape.image.height)
                    .flex_none(),
            )
            // their clicks theirs, not the editor's press-and-drag layer under the rows
            // on a chip of the box's surface, so it shows on any picture
            .child(
                div()
                    .absolute()
                    .top_1()
                    .right_1()
                    .rounded_md()
                    .bg(rgb(palette.surface))
                    .occlude()
                    .child(remove),
            )
            .children(status.map(|status| {
                div()
                    .absolute()
                    .left_1()
                    .right_1()
                    .bottom_1()
                    .flex()
                    .occlude()
                    .child(status)
            }))
            .into_any_element()
    }

    /// What a picture's corner says while it isn't sent: "Uploading…", or why it failed with Retry.
    fn picture_status(id: u64, state: &PictureState, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pill = || div().px_2().py_0p5().rounded_md().bg(rgb(palette.surface)).text_xs();
        match state {
            PictureState::Sent(_) | PictureState::Hosted(_) => None,
            PictureState::Sending => Some(
                pill()
                    .text_color(rgb(palette.brand))
                    .child(crate::l10n::tr("Uploading…"))
                    .into_any_element(),
            ),
            PictureState::Failed(why) => Some(
                pill()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(rgb(crate::theme::DANGER))
                    .child(div().flex_1().min_w_0().truncate().child(why.clone()))
                    .child(selected_by(
                        format!("editor-picture-retry-{id}"),
                        icon_button(("editor-picture-retry", id), Glyph::REFRESH, "Retry upload")
                            .xsmall()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_picture_state(id, PictureState::Sending, cx);
                                cx.emit(EditorEvent::Picture(id));
                            })),
                    ))
                    .into_any_element(),
            ),
        }
    }
}
