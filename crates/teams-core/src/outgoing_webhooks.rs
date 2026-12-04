//! A team's outgoing webhook made or changed in the steps of browser Teams (`docs/protocol/bots.md`, "Outgoing
//! webhooks", `teams_proto::outgoing_webhook`):
//!
//! - **Create**: the interceptor bot's membership read; its add as an owner only when the read answers `404`; with a
//!   picture, its AMS object and bytes; then the new definition. The answer's id and token are the result.
//! - **Edit**: a new picture's object and bytes first; then the whole definition with the webhook's current token.
//!
//! Each write is a one-attempt team write through the outbox ([`crate::team_admin`]), the picture's as a picture
//! write; the read goes through the client's read path. A create that the service took but whose answer gives no id
//! or token still succeeds, with no webhook to show. A picture that is not a PNG of at most 30 KB is refused before any request, and so is an edit
//! of a webhook whose token the list did not give. A failed step stops the steps after it.

use teams_proto::{
    Client, CreatePicture, CreateWebhookPicture, Credentials, HttpError, HttpTransport, InterceptorMember,
    OutgoingWebhook, PastedFormat, PastedPicture, TeamWrite, Transport, UploadPicture, WEBHOOK_PICTURE_REFUSED,
    WebhookForm, WebhookManifest, WebhookPicture, webhook_picture_url,
};

use crate::engine::EngineError;
use crate::outbox::Outbox;
use crate::team_admin::{TeamWritten, WriteKind, send, send_as};

fn not_changed() -> EngineError {
    EngineError::TeamNotChanged { code: None }
}

/// Whether `write` is a webhook's create or edit, which [`write`] sends as its steps.
pub(crate) fn is_webhook_write(write: &TeamWrite) -> bool {
    matches!(
        write,
        TeamWrite::CreateOutgoingWebhook { .. } | TeamWrite::ChangeOutgoingWebhook { .. }
    )
}

/// Sends a webhook's create or edit as its steps (see the module docs).
pub(crate) async fn write<C, T>(
    client: &Client<HttpTransport<C>>,
    outbox: &Outbox<T>,
    write: &TeamWrite,
) -> Result<TeamWritten, EngineError>
where
    C: Credentials + 'static,
    T: Transport<Error = HttpError>,
{
    match write {
        TeamWrite::CreateOutgoingWebhook { team, group, form } => create(client, outbox, team, group, form).await,
        TeamWrite::ChangeOutgoingWebhook { team, webhook, form } => change(client, outbox, team, webhook, form).await,
        _ => Err(not_changed()),
    }
}

fn picture_checked(form: &WebhookForm) -> Result<(), EngineError> {
    if form.picture_fits() {
        Ok(())
    } else {
        Err(EngineError::TeamNotChanged {
            code: Some(WEBHOOK_PICTURE_REFUSED.to_owned()),
        })
    }
}

async fn create<C, T>(
    client: &Client<HttpTransport<C>>,
    outbox: &Outbox<T>,
    team: &str,
    group: &str,
    form: &WebhookForm,
) -> Result<TeamWritten, EngineError>
where
    C: Credentials + 'static,
    T: Transport<Error = HttpError>,
{
    picture_checked(form)?;
    if !interceptor_on(client, team).await? {
        let add = TeamWrite::AddWebhookInterceptor {
            team: team.to_owned(),
            group: group.to_owned(),
        };
        send(outbox, &add).await?;
    }
    let picture_url = match &form.picture {
        WebhookPicture::Set(bytes) => upload(client, outbox, team, bytes).await?,
        WebhookPicture::Keep | WebhookPicture::Remove => String::new(),
    };
    let manifest = WebhookManifest::new_webhook(form, &picture_url);
    let definition = TeamWrite::WebhookDefinition {
        team: team.to_owned(),
        manifest: manifest.clone(),
    };
    let body = send(outbox, &definition).await?;
    let created = manifest.created(team, &body);
    if created.is_none() {
        // The service made the webhook: a failure here would let a second Create make a second one.
        log::info!("an outgoing webhook's create answer gave no id or no token");
    }
    Ok(TeamWritten {
        created_webhook: created,
        ..TeamWritten::default()
    })
}

async fn change<C, T>(
    client: &Client<HttpTransport<C>>,
    outbox: &Outbox<T>,
    team: &str,
    hook: &OutgoingWebhook,
    form: &WebhookForm,
) -> Result<TeamWritten, EngineError>
where
    C: Credentials + 'static,
    T: Transport<Error = HttpError>,
{
    picture_checked(form)?;
    if hook.token.is_none() {
        log::info!("an outgoing webhook without its token can't be changed");
        return Err(not_changed());
    }
    let picture_url = match &form.picture {
        WebhookPicture::Set(bytes) => upload(client, outbox, team, bytes).await?,
        WebhookPicture::Keep => hook.picture_url.clone().unwrap_or_default(),
        WebhookPicture::Remove => String::new(),
    };
    let manifest = WebhookManifest::changed(hook, form, &picture_url).ok_or_else(not_changed)?;
    send(
        outbox,
        &TeamWrite::WebhookDefinition {
            team: team.to_owned(),
            manifest,
        },
    )
    .await?;
    Ok(TeamWritten::default())
}

/// Whether the interceptor bot is on `team`: a `404` says that it is not; any other failure stops the create.
async fn interceptor_on<C: Credentials + 'static>(
    client: &Client<HttpTransport<C>>,
    team: &str,
) -> Result<bool, EngineError> {
    let read = InterceptorMember { team: team.to_owned() };
    match client.read(&read).await {
        Ok(_) => Ok(true),
        Err(HttpError::Status(answer)) if answer.status() == 404 => Ok(false),
        Err(error) => {
            log::info!("the interceptor bot's membership read failed: {error}");
            Err(not_changed())
        }
    }
}

/// The picture's AMS object, readable by `team`, and its bytes; the webhook's picture URL.
async fn upload<C, T>(
    client: &Client<HttpTransport<C>>,
    outbox: &Outbox<T>,
    team: &str,
    bytes: &[u8],
) -> Result<String, EngineError>
where
    C: Credentials + 'static,
    T: Transport<Error = HttpError>,
{
    let create = CreateWebhookPicture::new(team).ok_or_else(not_changed)?;
    let answer = send_as(outbox, &create, WriteKind::Picture).await?;
    let object = CreatePicture::read_answer(&answer).ok_or_else(|| {
        log::info!("the picture service's answer named no object");
        not_changed()
    })?;
    let picture = PastedPicture {
        format: PastedFormat::Png,
        bytes: bytes.to_vec(),
    };
    let upload = UploadPicture::new(&object, &picture).ok_or_else(not_changed)?;
    send_as(outbox, &upload, WriteKind::Picture).await?;
    webhook_picture_url(client.transport().cloud(), &object).ok_or_else(not_changed)
}
