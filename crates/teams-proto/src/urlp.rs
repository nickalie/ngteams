//! The picture of a link's preview, as Teams shows it on the card under a message (`docs/protocol/chat.md`, "Link
//! previews"): the message's `properties.links` entry names it as the async gateway's URL preview service's thumbnail of
//! the page's picture (`https://<region>-prod.asyncgw.teams.microsoft.com/urlp/v1/url/image/Thumbnail?url=<picture>`),
//! the service fetching the page's picture itself, so the reader's client never reaches the page's site.
//! [`LinkPreviewPicture`] is that read: `GET urlp/v1/url/image/Thumbnail?url=<picture>` on [`Service::Ams`] (the same
//! async gateway, with the same `ic3` token and `x-ms-migration: True` the web client's URL preview reads carry),
//! nothing sent but the picture's link taken from the message.
//!
//! [`UrlPreviewRead`] is the compose box's read of a link's preview before it sends (`docs/protocol/chat.md`, "A
//! link's preview in the compose box"): `GET urlp/v1/url/richInfo?url=<link>` on the same gateway, with the same token,
//! answered with what the page says of itself and the thumbnail of its picture. Only the link goes out.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::ams::{PastedFormat, PastedPicture};
use crate::client::Response;
use crate::endpoint::{Endpoint, Service};
use crate::read::Read;

/// The longest picture link read.
const MAX_LINK: usize = 2048;

/// The thumbnail's path on the async gateway.
const THUMBNAIL_PATH: [&str; 5] = ["urlp", "v1", "url", "image", "Thumbnail"];

/// The preview read's path on the async gateway.
const RICH_INFO_PATH: [&str; 4] = ["urlp", "v1", "url", "richInfo"];

/// The longest title and description kept, in characters.
const MAX_TEXT: usize = 1000;

/// The path of the async gateway's copy of a picture (a link's app card's `appIcon`).
const CONTENT_PATH: [&str; 4] = ["urlp", "v1", "url", "content"];

/// `GET urlp/v1/url/image/Thumbnail?url=<picture>` on the account's async gateway: a link preview's picture. Its answer
/// is read with [`LinkPreviewPicture::read_answer`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LinkPreviewPicture {
    picture: String,
}

impl LinkPreviewPicture {
    /// The read of the thumbnail a preview's `previewurl` names: `https` on an async gateway host
    /// (`<name>.asyncgw.teams.microsoft.com`), no port, user info or fragment, the path exactly
    /// `/urlp/v1/url/image/Thumbnail` and the query one `url`, an `http` or `https` link of at most 2048 bytes. `None`
    /// for anything else.
    #[must_use]
    pub fn of(src: &str) -> Option<Self> {
        Self::of_in(&crate::Cloud::Microsoft, src)
    }

    /// Reads a message URL within the account's media service boundary.
    #[must_use]
    pub fn of_in(cloud: &crate::Cloud, src: &str) -> Option<Self> {
        if !cloud.is_microsoft() {
            let url = Url::parse(src.trim()).ok()?;
            let projected = cloud.project(&url, "/ams", "https://urlp.asyncgw.teams.microsoft.com")?;
            return Self::of(projected.as_str());
        }
        gateway_picture(src, &THUMBNAIL_PATH).map(|picture| Self { picture })
    }

    /// The `src` a card's picture (`picture`, an `http` or `https` link of at most 2048 bytes) is asked for by
    /// (`crate::chat::card`): the async gateway's thumbnail of it, as a link preview's picture is read, so the reader's
    /// client never reaches the picture's site. The host it names is a stand-in: the read goes to the account's own
    /// gateway ([`Service::Ams`]), as every thumbnail read does. `None` for any other link.
    #[must_use]
    pub fn card_picture_src(picture: &str) -> Option<String> {
        Self::card_picture_src_in(&crate::Cloud::Microsoft, picture)
    }

    /// Constructs a card thumbnail URL on the account's media service.
    #[must_use]
    pub fn card_picture_src_in(cloud: &crate::Cloud, picture: &str) -> Option<String> {
        let picture = picture.trim();
        let parsed = Url::parse(picture).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") || picture.len() > MAX_LINK {
            return None;
        }
        let mut src = cloud
            .service_url(
                "https://urlp.asyncgw.teams.microsoft.com/urlp/v1/url/image/Thumbnail",
                "/ams/urlp/v1/url/image/Thumbnail",
            )
            .ok()?;
        src.query_pairs_mut().append_pair("url", picture);
        Self::of_in(cloud, src.as_str()).map(|_| src.into())
    }

    /// The page's picture the thumbnail is of.
    #[must_use]
    pub fn picture(&self) -> &str {
        &self.picture
    }

    /// The picture the answer gives: its bytes when they are a PNG, JPEG, GIF or WebP picture (by their signature), else
    /// `None`.
    #[must_use]
    pub fn read_answer(&self, answer: &Response) -> Option<PastedPicture> {
        let bytes = answer.body();
        let format = PastedFormat::sniff(bytes)?;
        Some(PastedPicture {
            format,
            bytes: bytes.to_vec(),
        })
    }
}

impl Read for LinkPreviewPicture {
    fn service(&self) -> Service {
        Service::Ams
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint::new(THUMBNAIL_PATH).with_query("url", self.picture.as_str())
    }
}

/// A link's preview as the gateway answered it, and as a message's `properties.links` entry carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UrlPreview {
    /// The link the preview is of, as the text has it.
    pub url: String,
    /// The page's title, as the gateway answered it (Teams sends it untrimmed).
    pub title: String,
    pub description: Option<String>,
    /// The gateway's thumbnail of the page's picture (the entry's `previewurl`); `None` when the page has none.
    pub picture: Option<String>,
}

impl UrlPreview {
    /// The link's host, which the card names the site by.
    #[must_use]
    pub fn site(&self) -> String {
        Url::parse(&self.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Whether the box and a message draw its card: a title, and a picture or a description. Teams drew none for a
    /// page with a title alone.
    #[must_use]
    pub fn has_card(&self) -> bool {
        !self.title.trim().is_empty() && (self.picture.is_some() || self.description.is_some())
    }

    /// Whether it is a preview the account's `cloud` may send: an `http` or `https` link of at most 2048 bytes, a
    /// title, texts of at most 1000 characters, and a picture that is the gateway's thumbnail ([`LinkPreviewPicture`]).
    #[must_use]
    pub fn is_in(&self, cloud: &crate::Cloud) -> bool {
        let text_fits = |text: &str| text.chars().count() <= MAX_TEXT;
        is_web_link(&self.url)
            && !self.title.trim().is_empty()
            && text_fits(&self.title)
            && self.description.as_deref().is_none_or(text_fits)
            && self
                .picture
                .as_deref()
                .is_none_or(|picture| LinkPreviewPicture::of_in(cloud, picture).is_some())
    }
}

/// `GET urlp/v1/url/richInfo?url=<link>` on the account's async gateway: a link's preview, read as the compose box
/// sees the link. Its answer is read with [`UrlPreviewRead::read_answer`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UrlPreviewRead {
    url: String,
}

impl UrlPreviewRead {
    /// The read of `url`'s preview: an `http` or `https` link with a host, of at most 2048 bytes. `None` for anything
    /// else.
    #[must_use]
    pub fn of(url: &str) -> Option<Self> {
        let url = url.trim();
        is_web_link(url).then(|| Self { url: url.to_owned() })
    }

    /// The link it reads.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The preview the answer gives (its `urlInfo`): `None` for a failed read, an answer of another shape or one
    /// without a title. A thumbnail that isn't the gateway's, in the account's `cloud`, is left out.
    #[must_use]
    pub fn read_answer(&self, cloud: &crate::Cloud, answer: &Response) -> Option<UrlPreview> {
        if !answer.is_success() {
            return None;
        }
        let body: Value = serde_json::from_slice(answer.body()).ok()?;
        let info = body.get("urlInfo")?.as_object()?;
        let text = |key: &str| {
            let text = info.get(key)?.as_str()?;
            (!text.trim().is_empty()).then(|| text.chars().take(MAX_TEXT).collect::<String>())
        };
        let title = text("title")?;
        let picture = info
            .get("thumbnail")
            .and_then(Value::as_str)
            .filter(|picture| LinkPreviewPicture::of_in(cloud, picture).is_some())
            .map(str::to_owned);
        Some(UrlPreview {
            url: self.url.clone(),
            title,
            description: text("description"),
            picture,
        })
    }
}

impl Read for UrlPreviewRead {
    fn service(&self) -> Service {
        Service::Ams
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint::new(RICH_INFO_PATH).with_query("url", self.url.as_str())
    }
}

/// An `http` or `https` URL with a host, of at most [`MAX_LINK`] bytes.
fn is_web_link(link: &str) -> bool {
    link.len() <= MAX_LINK
        && Url::parse(link).is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
}

/// The picture inside the async gateway's copy of it (`urlp/v1/url/content?url=<picture>`, as a link's app card's
/// `appIcon` names it), with the same rules as [`LinkPreviewPicture::of`]. `None` for anything else.
pub(crate) fn content_picture(src: &str) -> Option<String> {
    gateway_picture(src, &CONTENT_PATH)
}

/// The picture link of an async gateway URL at `path`: `https` on an async gateway host
/// (`<name>.asyncgw.teams.microsoft.com`), no port, user info or fragment, the path exactly `path` and the query one
/// `url`, an `http` or `https` link of at most 2048 bytes. `None` for anything else.
fn gateway_picture(src: &str, path: &[&str]) -> Option<String> {
    let url = Url::parse(src.trim()).ok()?;
    let host = url.host_str()?;
    let on_gateway = host
        .strip_suffix(".asyncgw.teams.microsoft.com")
        .is_some_and(is_host_name);
    let plain = url.scheme() == "https"
        && on_gateway
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none();
    let segments: Vec<&str> = url.path_segments()?.collect();
    if !plain || segments != path {
        return None;
    }
    let mut pairs = url.query_pairs();
    let (name, picture) = pairs.next()?;
    if name != "url" || pairs.next().is_some() || picture.len() > MAX_LINK {
        return None;
    }
    let parsed = Url::parse(&picture).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| picture.into_owned())
}

/// A host's own name before the async gateway's domain: lowercase ASCII letters, digits and `-` (`us-prod`).
fn is_host_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}
