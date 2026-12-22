//! A team's outgoing webhooks as browser Teams keeps them (`docs/protocol/bots.md`, "Outgoing webhooks"): the list
//! from the team's apps read and the create answer, read from the synthetic fixtures
//! `tests/fixtures/mt/outgoing-webhook*.json`, and each step's wire. JSON is compared as parsed values.

use serde_json::{Value, json};
use teams_proto::{
    Cloud, CreateWebhookPicture, INTERCEPTOR_BOT, InterceptorMember, Method, OutgoingWebhook, Read, Request,
    SecurityToken, Service, TeamWrite, WEBHOOK_PICTURE_LIMIT, WebhookForm, WebhookManifest, WebhookPicture,
    webhook_picture_fits, webhook_picture_url,
};

const LIST: &str = include_str!("../../../tests/fixtures/mt/outgoing-webhooks.json");
const CREATED: &str = include_str!("../../../tests/fixtures/mt/outgoing-webhook-created.json");
const TEAM: &str = "19:synthetic-team@thread.tacv2";
const GROUP: &str = "made-up-group";
const HOOK: &str = "made-up-hook-1";
const TOKEN: &str = "made-up-token-1";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade-up";

fn listed() -> Vec<OutgoingWebhook> {
    OutgoingWebhook::team_apps_answer(TEAM, LIST.as_bytes())
}

/// The first listed webhook with its token, as an older own server lists it for an owner.
fn with_token() -> OutgoingWebhook {
    OutgoingWebhook {
        token: Some(SecurityToken::new(TOKEN)),
        ..listed()[0].clone()
    }
}

fn form() -> WebhookForm {
    WebhookForm {
        name: "Build bot".to_owned(),
        callback_url: "https://hooks.example.test/build".to_owned(),
        description: "Builds".to_owned(),
        picture: WebhookPicture::Keep,
    }
}

#[test]
fn the_list_is_the_team_s_installed_apps_with_custom_bots_by_name() {
    let hooks = listed();
    let names: Vec<&str> = hooks.iter().map(|hook| hook.name.as_str()).collect();
    assert_eq!(
        names,
        ["Build bot", "Lunch"],
        "not an app without customBots, one not installed, one without a name, or another team's"
    );
    let build = &hooks[0];
    assert_eq!(build.id, HOOK);
    assert_eq!(build.mri, format!("28:{HOOK}"));
    assert_eq!(build.team, TEAM);
    assert_eq!(build.description, "Tells the team the state of a build.");
    assert!(build.can_manage);
    assert_eq!(build.callback_url.as_deref(), Some("https://hooks.example.test/build"));
    assert_eq!(build.token, None, "Teams gives an owner an empty secret");
    assert_eq!(
        build.picture_url.as_deref(),
        Some("https://us-api.asm.skype.com/v1/objects/0-wus-d1-made-up-picture-1/views/imgo")
    );
}

#[test]
fn a_definition_without_the_address_is_a_webhook_no_one_here_manages() {
    let lunch = &listed()[1];
    assert!(!lunch.can_manage);
    assert_eq!(lunch.callback_url, None);
    assert_eq!(lunch.token, None);
    assert_eq!(
        lunch.picture_url.as_deref(),
        Some("https://statics.teams.microsoft.com/evergreen-assets/apps/placeholder_largeimage.png")
    );
    let plain = json!({"id": HOOK, "name": "Plain", "largeImageUrl": "", "customBots": [{}]});
    let plain = OutgoingWebhook::of_definition(TEAM, &plain).expect("a webhook");
    assert_eq!(plain.picture_url, None, "an empty image URL is no picture");
    assert!(OutgoingWebhook::team_apps_answer(TEAM, b"not json").is_empty());
    assert!(OutgoingWebhook::team_apps_answer(TEAM, b"{}").is_empty());
    let bare: Value = serde_json::from_str(LIST).unwrap_or_default();
    let top = bare.get("value").cloned().unwrap_or_default();
    assert_eq!(
        OutgoingWebhook::team_apps_answer(TEAM, top.to_string().as_bytes()).len(),
        2,
        "the answer without its value envelope"
    );
}

#[test]
fn a_webhooks_debug_leaves_its_address_and_token_out() {
    let shown = format!("{:?}", with_token());
    assert!(
        !shown.contains("hooks.example.test") && !shown.contains(TOKEN),
        "{shown}"
    );
}

#[test]
fn the_create_answer_gives_the_id_and_the_token_under_value_or_at_the_top() {
    let manifest = WebhookManifest::new_webhook(&form(), "");
    let created = manifest.created(TEAM, CREATED.as_bytes()).expect("a created webhook");
    assert_eq!(created.webhook.id, "made-up-hook-3");
    assert_eq!(created.webhook.mri, "28:made-up-hook-3");
    assert_eq!(created.webhook.team, TEAM);
    assert_eq!(created.webhook.name, "Release notes");
    assert_eq!(
        created.webhook.callback_url.as_deref(),
        Some("https://hooks.example.test/notes")
    );
    assert_eq!(created.token.as_str(), "made-up-token-3");
    assert_eq!(created.webhook.token.as_ref(), Some(&created.token));
    let shown = format!("{created:?}");
    assert!(
        !shown.contains("made-up-token"),
        "the token never reaches a log: {shown}"
    );

    let at_top = manifest.created(TEAM, definition_created().to_string().as_bytes());
    assert_eq!(at_top, Some(created), "as an older own server answers");

    let sparse = json!({"id": "made-up-hook-7", "customBots": [{"secret": "made-up-token-7"}]});
    let filled = manifest
        .created(TEAM, sparse.to_string().as_bytes())
        .expect("id and token");
    assert_eq!(filled.webhook.name, "Build bot", "a field left out is the one sent");
    assert_eq!(
        filled.webhook.callback_url.as_deref(),
        Some("https://hooks.example.test/build")
    );
}

/// The definition in the create's answer.
fn definition_created() -> Value {
    let answer: Value = serde_json::from_str(CREATED).unwrap_or_default();
    answer["value"].clone()
}

#[test]
fn a_create_answer_without_an_id_or_a_token_is_none() {
    let manifest = WebhookManifest::new_webhook(&form(), "");
    let definition = definition_created();
    let mut no_token = definition.clone();
    no_token["customBots"][0]["secret"] = json!("");
    let mut no_id = definition.clone();
    no_id["id"] = json!("");
    let mut no_bots = definition;
    no_bots["customBots"] = json!([]);
    for body in [no_token, no_id, no_bots, json!([]), json!({"value": {}})] {
        assert!(manifest.created(TEAM, body.to_string().as_bytes()).is_none(), "{body}");
    }
    assert!(manifest.created(TEAM, b"not json").is_none());
}

#[test]
fn the_interceptor_read_asks_the_chat_service_for_the_bot_on_the_team() {
    let read = InterceptorMember { team: TEAM.to_owned() };
    assert_eq!(Read::service(&read), Service::ChatService);
    assert_eq!(
        Read::endpoint(&read).segments(),
        ["v1", "threads", TEAM, "members", INTERCEPTOR_BOT]
    );
    assert!(INTERCEPTOR_BOT.starts_with("28:"));
}

#[test]
fn the_interceptor_is_added_as_an_owner_with_bots_allowed() {
    let add = TeamWrite::AddWebhookInterceptor {
        team: TEAM.to_owned(),
        group: GROUP.to_owned(),
    };
    assert!(add.is_write());
    assert_eq!(add.service(), Service::MiddleTier);
    assert_eq!(add.method(), Method::Put);
    let endpoint = add.endpoint();
    assert_eq!(endpoint.segments(), ["beta", "teams", TEAM, "bulkUpdateRoledMembers"]);
    assert_eq!(endpoint.query(), [("allowBotsInChannel".to_owned(), "true".to_owned())]);
    assert_eq!(
        add.body(),
        Some(json!({"users": [{"mri": INTERCEPTOR_BOT, "role": 1}], "groupId": GROUP}))
    );
}

fn manifest_body(id: &str, picture: &str, secret: &str) -> Value {
    json!({
        "manifestVersion": "0.4", "id": id, "accentColor": "#ffffff", "version": "1",
        "developerName": "Microsoft", "developerUrl": "https://microsoft.com",
        "privacyUrl": "https://microsoft.com", "termsOfUseUrl": "https://microsoft.com",
        "name": "Build bot", "shortDescription": "Builds", "longDescription": "Builds",
        "smallImageUrl": picture, "largeImageUrl": picture,
        "customBots": [{"endpointUrl": "https://hooks.example.test/build", "secret": secret}],
    })
}

#[test]
fn a_new_definition_is_posted_with_an_empty_id_and_secret() {
    let picture = "https://us-api.asm.skype.com/v1/objects/0-wus-d1-made-up/views/imgo";
    let create = TeamWrite::WebhookDefinition {
        team: TEAM.to_owned(),
        manifest: WebhookManifest::new_webhook(&form(), picture),
    };
    assert!(create.is_write());
    assert_eq!(create.service(), Service::MiddleTier);
    assert_eq!(create.method(), Method::Post);
    assert_eq!(
        create.endpoint().segments(),
        ["beta", "teams", TEAM, "apps", "definitions"]
    );
    assert!(create.endpoint().query().is_empty());
    assert_eq!(create.body(), Some(manifest_body("", picture, "")));
}

#[test]
fn an_edit_puts_the_whole_definition_with_the_secret_as_listed() {
    let manifest = WebhookManifest::changed(&listed()[0], &form(), "");
    let change = TeamWrite::WebhookDefinition {
        team: TEAM.to_owned(),
        manifest,
    };
    assert_eq!(change.method(), Method::Put);
    assert_eq!(
        change.endpoint().segments(),
        ["beta", "teams", TEAM, "apps", "definitions", HOOK]
    );
    assert_eq!(
        change.body(),
        Some(manifest_body(HOOK, "", "")),
        "no picture: empty image URLs"
    );
    assert_eq!(
        WebhookManifest::changed(&with_token(), &form(), "").body(),
        manifest_body(HOOK, "", TOKEN)
    );
}

#[test]
fn a_remove_is_the_team_app_s_removal() {
    let remove = TeamWrite::RemoveApp {
        team: TEAM.to_owned(),
        app: HOOK.to_owned(),
    };
    assert_eq!(remove.method(), Method::Delete);
    assert_eq!(
        remove.endpoint().segments(),
        ["beta", "teams", TEAM, "apps", "entitlements", HOOK]
    );
    assert_eq!(remove.body(), None);
}

#[test]
fn the_dialog_s_writes_are_not_sent_as_they_are() {
    let create = TeamWrite::CreateOutgoingWebhook {
        team: TEAM.to_owned(),
        group: GROUP.to_owned(),
        form: form(),
    };
    let change = TeamWrite::ChangeOutgoingWebhook {
        team: TEAM.to_owned(),
        webhook: Box::new(listed()[0].clone()),
        form: form(),
    };
    assert!(!create.routable() && !change.routable(), "the engine sends their steps");
}

#[test]
fn the_picture_object_is_readable_by_the_team_and_its_url_is_the_inline_view() {
    let create = CreateWebhookPicture::new(TEAM).expect("a team");
    assert_eq!(create.service(), Service::Ams);
    assert_eq!(create.method(), Method::Post);
    assert_eq!(
        create.body(),
        Some(json!({"type": "pish/image", "permissions": {TEAM: ["read"]}, "sharingMode": "Unknown"}))
    );
    assert_eq!(
        webhook_picture_url(&Cloud::Microsoft, "0-wus-d1-made-up").as_deref(),
        Some("https://us-api.asm.skype.com/v1/objects/0-wus-d1-made-up/views/imgo")
    );
    assert_eq!(webhook_picture_url(&Cloud::Microsoft, "../x"), None);
}

#[test]
fn only_a_png_of_30_kb_at_most_is_a_webhook_s_picture() {
    assert!(webhook_picture_fits(PNG));
    let largest = [PNG, &vec![0; WEBHOOK_PICTURE_LIMIT - PNG.len()]].concat();
    assert!(webhook_picture_fits(&largest));
    let larger = [largest.as_slice(), &[0]].concat();
    assert!(!webhook_picture_fits(&larger));
    assert!(!webhook_picture_fits(&[0xFF, 0xD8, 0xFF, 0xE0]), "not a JPEG");
    assert!(!webhook_picture_fits(b""));
    let set = |bytes: &[u8]| WebhookForm {
        picture: WebhookPicture::Set(bytes.to_vec()),
        ..form()
    };
    assert!(set(PNG).picture_fits());
    assert!(!set(b"GIF89a").picture_fits());
    assert!(form().picture_fits());
}

#[test]
fn a_forms_and_a_manifests_debug_leave_the_address_the_token_and_the_picture_out() {
    let form = WebhookForm {
        picture: WebhookPicture::Set(vec![0x89, 0x50]),
        ..form()
    };
    let shown = format!("{form:?}");
    assert!(
        !shown.contains("hooks.example.test") && !shown.contains("137"),
        "{shown}"
    );
    let manifest = WebhookManifest::changed(&with_token(), &form, "");
    let shown = format!("{manifest:?}");
    assert!(
        !shown.contains("hooks.example.test") && !shown.contains(TOKEN),
        "{shown}"
    );
}

#[test]
fn a_webhook_is_an_app_whose_bot_answers_in_the_teams_channels() {
    let hooks = listed();
    let app = hooks[0].app();
    assert_eq!(app.app.id, HOOK);
    assert_eq!(app.app.name, "Build bot");
    assert_eq!(app.app.developer, teams_proto::OUTGOING_WEBHOOK_MAKER);
    assert!(app.has_bot);
    assert!(app.definition.is_outgoing_webhook());
    assert_eq!(
        app.definition.mentionable_bot(true).map(|bot| bot.as_str().to_owned()),
        Some(format!("28:{HOOK}"))
    );
    assert_eq!(app.definition.mentionable_bot(false), None, "not in group chats");
    assert_eq!(app.definition.personal_bot(), None);
    assert_eq!(app.definition.large_image_url(), hooks[0].picture_url.as_deref());
    let plain = OutgoingWebhook {
        picture_url: None,
        ..hooks[0].clone()
    };
    assert_eq!(plain.app().definition.large_image_url(), None);
    let shown = format!("{:?}", app.definition);
    assert!(!shown.contains(TOKEN), "{shown}");
    let other = OutgoingWebhook {
        mri: "28:made-up-bot".to_owned(),
        ..hooks[0].clone()
    };
    assert_eq!(
        other
            .app()
            .definition
            .mentionable_bot(true)
            .map(|bot| bot.as_str().to_owned()),
        Some("28:made-up-bot".to_owned()),
        "its mri names its bot"
    );
}
