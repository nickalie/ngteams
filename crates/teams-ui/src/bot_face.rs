//! A bot as the views show it, as Teams does: by its app's name, with the app's icon on a rounded tile rather than a
//! person's circle (a chat list's row, a bot chat's header and its "new conversation" intro, its messages, the
//! mention picker). The engine finds the app by the bot's id ([`Core::bot_app`]); a bot no app names keeps the name
//! its messages give and Teams' bot head. Nothing is asked while the account's cloud serves neither apps nor outgoing
//! webhooks; without apps, only a webhook the engine read is found ([`Core::known_bot_app`]).

use gpui::{
    Div, InteractiveElement as _, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, div, img, px, rgb,
};
use teams_proto::StoreApp;

use crate::bridge::Core;
use crate::icons::Glyph;
use crate::people::{self, Picture};
use crate::theme::Palette;

/// A bot's app, and its icon once read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotApp {
    pub app: StoreApp,
    pub picture: Option<Picture>,
}

impl BotApp {
    /// The app's name, as Teams names the bot.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.app.app.name
    }
}

/// Whether `mri` is a bot's or a service's (`28:`).
#[must_use]
pub fn is_bot(mri: &str) -> bool {
    mri.starts_with("28:")
}

/// The app of `bot` (`28:<id>`) with its icon, as the engine finds it; `None` when no app names it or the account's
/// cloud serves neither apps nor outgoing webhooks. Without apps, only a webhook the engine read names it.
pub async fn bot_app(core: &dyn Core, bot: &str) -> Option<BotApp> {
    let app = store_app(core, bot).await?;
    Some(with_picture(core, app).await)
}

/// The app of `bot` as [`bot_app`] finds it, without its icon.
pub async fn store_app(core: &dyn Core, bot: &str) -> Option<StoreApp> {
    let served = core.capabilities();
    if !(served.apps || served.outgoing_webhooks) || !is_bot(bot) {
        return None;
    }
    let app = if served.apps {
        core.bot_app(bot.to_owned())
    } else {
        core.known_bot_app(bot.to_owned())
    };
    app.await.ok().flatten()
}

/// Whether the outgoing webhooks of `conversation`'s team are read before its bots are looked up: a channel, on a
/// cloud that serves outgoing webhooks.
#[must_use]
pub fn reads_webhooks(core: &dyn Core, conversation: &str) -> bool {
    core.capabilities().outgoing_webhooks
        && teams_proto::is_team_thread_id(conversation.split(';').next().unwrap_or_default())
}

/// Reads the outgoing webhooks of the team of the channel `conversation`, so the bot index knows their replies'
/// senders.
pub async fn read_webhooks(core: &dyn Core, conversation: &str) {
    if let Some(team) = crate::compose::channel_team(core, conversation).await {
        let _ = core.outgoing_webhooks(team).await;
    }
}

/// [`bot_app`] for the other one a 1:1 chat's id names, which may be a person: only an app the engine already knows
/// of, or the account's, names it.
pub async fn known_bot_app(core: &dyn Core, id: &str) -> Option<BotApp> {
    if !core.capabilities().apps {
        return None;
    }
    let app = core.known_bot_app(id.to_owned()).await.ok().flatten()?;
    Some(with_picture(core, app).await)
}

/// An outgoing webhook's picture at `url`, read by the engine: an AMS image, or Teams' placeholder, a public app tile,
/// for a webhook without one.
pub async fn webhook_picture(core: &dyn Core, url: &str) -> Option<teams_core::PictureBytes> {
    let read = if teams_proto::AppPicture::of(url).is_some() {
        core.app_picture(url.to_owned())
    } else {
        core.message_picture(url.to_owned())
    };
    read.await.ok().flatten()
}

/// `app` with its icon, read by the engine (once a run); an outgoing webhook's is [`webhook_picture`].
pub async fn with_picture(core: &dyn Core, app: StoreApp) -> BotApp {
    if app.definition.is_outgoing_webhook() {
        let picture = match app.definition.large_image_url() {
            Some(url) => webhook_picture(core, url)
                .await
                .and_then(|picture| people::sniffed_image(&picture.bytes)),
            None => None,
        };
        return BotApp { app, picture };
    }
    let picture = match app.definition.large_image_url() {
        Some(url) => core
            .app_picture(url.to_owned())
            .await
            .ok()
            .flatten()
            .and_then(|bytes| people::app_image(&bytes)),
        None => None,
    };
    BotApp { app, picture }
}

/// A bot's avatar, `side` across: an outgoing webhook's picture over the whole tile; its app's icon on a tile with a
/// border; the app's initials on its colour while there is no icon; Teams' bot head on a quiet tile for a bot no app
/// names.
#[must_use]
pub fn tile(app: Option<&BotApp>, side: f32, palette: Palette) -> Div {
    let face = div()
        .size(px(side))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .overflow_hidden();
    match app {
        Some(BotApp {
            app,
            picture: Some(picture),
        }) if app.definition.is_outgoing_webhook() => face.child(
            img(std::sync::Arc::clone(picture.image()))
                .debug_selector(move || format!("webhook-face-{side}"))
                .size(px(side))
                .rounded_md()
                .object_fit(ObjectFit::Cover),
        ),
        Some(BotApp {
            picture: Some(picture), ..
        }) => face
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface))
            .child(img(std::sync::Arc::clone(picture.image())).size(px(side * 0.8))),
        Some(BotApp { app, picture: None }) => face
            .bg(rgb(app.app.accent.unwrap_or(palette.brand)))
            .text_color(rgb(0x00ff_ffff))
            .text_size(px((side * 0.36).max(9.0)))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(people::team_initials(&app.app.name)),
        None => face
            .bg(rgb(palette.hover))
            .text_color(rgb(palette.muted_foreground))
            .child(Glyph::BOT.icon().size(px(side * 0.5))),
    }
}
