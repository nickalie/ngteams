//! A link's preview card under a message's text, as Teams draws one (`docs/protocol/chat.md`, "Link previews"): the
//! page's picture on the left, cropped to fill, and beside it the page's title (14 px semibold, one line), its
//! description (12 px, two lines at most) and the site (12 px, muted), on a surface a shade off the bubble's; a click
//! opens the link through GPUI's `open_url`. The compose box draws the same card for the link it holds.
//!
//! On the account's own message each card has "Remove URL preview" (×) at its top right, drawn without hover as Teams
//! has it, except while a write on the message's links is not stored yet; someone else's message has none. Its click goes to the view at once, with no dialog ([`RemovePreview`]).
//!
//! The previews are read from the message's `properties.links` (`teams_proto::chat::link_previews`), never fetched by
//! the view: the picture is asked of the engine by the entry's `previewurl` as a message's picture is
//! (`crate::inline::picture`, the engine reading it as `teams_proto::LinkPreviewPicture`); while it is read a tinted
//! block stands in, and a card whose picture there is none of is drawn without one.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px, rgb,
};
use gpui_component::{Sizable as _, Size};
use teams_proto::chat::{LinkPreview, link_previews};

use crate::icons::{Glyph, icon_button, selected_by};
use crate::inline::{PictureSource, PictureState, picture};
use crate::rich_text::{opens, tint};
use crate::theme::Palette;

/// The card's height, which its picture fills (Teams' `9.6rem`, its `rem` 10 px).
pub const CARD_HEIGHT: f32 = 96.0;

/// The width of the card's picture.
pub const PICTURE_WIDTH: f32 = 120.0;

/// The widest a card is drawn.
pub const CARD_MAX_WIDTH: f32 = 460.0;

/// The size of a card's close mark: its 21 px glyph draws the × about 13 px across, as Teams does.
pub const CLOSE_MARK: f32 = 28.0;

/// The tooltip and accessible name of a card's close mark (Teams' "Remove URL Preview").
pub const REMOVE_PREVIEW: &str = "Remove URL preview";

/// What a card's close mark calls with the card's link: the view that drew it asks the engine to take the preview off.
#[derive(Clone)]
pub struct RemovePreview(Rc<Remove>);

/// What [`RemovePreview`] calls.
type Remove = dyn Fn(&str, &mut Window, &mut App);

impl RemovePreview {
    pub fn new(remove: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        Self(Rc::new(remove))
    }
}

/// The previews of the links a stored message carries ([`link_previews`] of its `properties.links`), in their order;
/// none for a message without `properties` or with `properties` that aren't a JSON object.
#[must_use]
pub fn previews_of(properties: Option<&str>) -> Vec<LinkPreview> {
    properties
        .and_then(|text| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text).ok())
        .map(|properties| link_previews(properties.get("links")))
        .unwrap_or_default()
}

/// The cards of `previews`, carried by the message `message`, one under another; `None` without previews. `source` is
/// the engine their pictures are asked of (none: no picture); `remove` what each card's close mark calls (none: no
/// close mark, as on someone else's message).
#[must_use]
pub fn cards(
    message: &str,
    previews: &[LinkPreview],
    source: Option<&PictureSource>,
    remove: Option<&RemovePreview>,
    palette: Palette,
) -> Option<AnyElement> {
    if previews.is_empty() {
        return None;
    }
    let message = message.to_owned();
    let cards: Vec<AnyElement> = previews
        .iter()
        .enumerate()
        .map(|(at, preview)| {
            let id = format!("{message}-{at}");
            let close = remove.map(|remove| (format!("link-preview-remove-{id}"), remove.clone()));
            Card {
                id,
                preview: preview.clone(),
                source: source.cloned(),
                palette,
                close,
            }
            .into_any_element()
        })
        .collect();
    Some(
        div()
            .debug_selector(move || format!("link-previews-{message}"))
            // as wide as Teams draws a card, however short the text over it: the bubble widens to it
            .w(px(CARD_MAX_WIDTH))
            .max_w_full()
            .pt_2()
            .flex()
            .flex_col()
            .gap_2()
            .children(cards)
            .into_any_element(),
    )
}

/// The card of `preview`, named `link-preview-<id>` among the cards drawn; its picture asked of `source`.
#[must_use]
pub fn card(id: &str, preview: LinkPreview, source: Option<PictureSource>, palette: Palette) -> Card {
    Card {
        id: id.to_owned(),
        preview,
        source,
        palette,
        close: None,
    }
}

/// One link's card. `id` names it among every card drawn: the message's id and the link's place.
#[derive(IntoElement)]
pub struct Card {
    id: String,
    preview: LinkPreview,
    source: Option<PictureSource>,
    palette: Palette,
    /// Its close mark's name and what the mark calls; none: no mark.
    close: Option<(String, RemovePreview)>,
}

impl Card {
    /// The card with its close mark, named `name`, calling `remove`.
    #[must_use]
    pub fn removable(self, name: impl Into<String>, remove: RemovePreview) -> Self {
        Self {
            close: Some((name.into(), remove)),
            ..self
        }
    }

    /// Its close mark at its top right, where Teams has it.
    fn close_mark(&self) -> Option<AnyElement> {
        let (name, remove) = self.close.clone()?;
        let url = self.preview.url.clone();
        Some(
            div()
                .absolute()
                .top_1()
                .right_2()
                .child(selected_by(
                    name.clone(),
                    icon_button(SharedString::from(name), Glyph::X, REMOVE_PREVIEW)
                        .with_size(Size::Size(px(CLOSE_MARK)))
                        .on_click(move |_, window, cx| {
                            // the card under the mark opens its link on a click
                            cx.stop_propagation();
                            (remove.0)(&url, window, cx);
                        }),
                ))
                .into_any_element(),
        )
    }

    /// Its picture, filling its side of the card; `None` when there is none to show.
    fn picture(&self, cx: &mut App) -> Option<AnyElement> {
        let src = self.preview.picture.as_deref()?;
        let shown = match picture(src, self.source.as_ref()?, cx) {
            PictureState::Missing => return None,
            PictureState::Reading => div()
                .size_full()
                .bg(tint(self.palette.foreground, 0.06))
                .into_any_element(),
            PictureState::Shown(image, _) => img(image).size_full().object_fit(ObjectFit::Cover).into_any_element(),
        };
        let id = self.id.clone();
        Some(
            div()
                .debug_selector(move || format!("link-preview-picture-{id}"))
                .flex_none()
                .w(px(PICTURE_WIDTH))
                .h_full()
                .overflow_hidden()
                .child(shown)
                .into_any_element(),
        )
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = self.palette;
        let picture = self.picture(cx);
        let close = self.close_mark();
        let id = self.id.clone();
        let url = self.preview.url.clone();
        let text = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pl_3()
            // the close mark keeps the title from running under it
            .pr(px(if close.is_some() { CLOSE_MARK + 12.0 } else { 12.0 }))
            .py_2()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector({
                        let id = id.clone();
                        move || format!("link-preview-title-{id}")
                    })
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.foreground))
                    .truncate()
                    .child(SharedString::from(self.preview.title.clone())),
            )
            .children(self.preview.description.clone().map(|description| {
                div()
                    .text_xs()
                    .line_height(px(16.0))
                    .text_color(rgb(palette.foreground))
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(SharedString::from(description))
            }))
            .child(
                div()
                    .mt_auto()
                    .text_xs()
                    .text_color(rgb(palette.muted_foreground))
                    .truncate()
                    .child(SharedString::from(self.preview.site.clone())),
            );
        div()
            .id(SharedString::from(format!("link-preview-{id}")))
            .debug_selector(move || format!("link-preview-{id}"))
            .relative()
            .w_full()
            .max_w(px(CARD_MAX_WIDTH))
            .h(px(CARD_HEIGHT))
            .flex()
            .rounded_md()
            .overflow_hidden()
            .bg(rgb(palette.background))
            .shadow_sm()
            .cursor_pointer()
            .children(picture)
            .child(text)
            .children(close)
            .on_click(move |_, _, cx| {
                if opens(&url) {
                    cx.open_url(&url);
                }
            })
    }
}
