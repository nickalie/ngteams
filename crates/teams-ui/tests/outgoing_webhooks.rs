//! A team's outgoing webhooks in Manage team's Apps tab, over a fake core (`docs/protocol/bots.md`, "Outgoing
//! webhooks"): "Upload an app"'s menu with "Create an outgoing webhook" for an owner while the cloud serves webhooks;
//! the create dialog, its checks and the token shown once with "Copy to clipboard"; a webhook's row among the
//! apps with its picture, its Edit on a click that sends the whole form, and its menu's Remove that asks first. Every id, name and token is made up.

#![cfg(test)]

#[expect(
    dead_code,
    reason = "the helpers every test file shares; these tests use some of them"
)]
mod common;

use std::sync::Arc;

use common::Rig;
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use teams_core::TeamWritten;
use teams_proto::{OutgoingWebhook, TeamWrite, WebhookForm, WebhookManifest, WebhookPicture};
use teams_store::{ChannelKind, Team, TeamChannel};
use teams_ui::ViewTrace;
use teams_ui::manage_team::ManageTab;
use teams_ui::settings::{Settings, SettingsModel};
use teams_ui::shell::{Shell, ShellParts};
use teams_ui::webhook_dialog::{NOT_A_VALID_URL, PICTURE_NOT_PNG, PICTURE_TOO_BIG, SUBMIT_FAILED, WebhookDialog};

const TEAM: &str = "19:team0001@thread.tacv2";
const PRIVATE: &str = "19:private0001@thread.tacv2";
const HOOK: &str = "00000000-0000-4000-8000-0000000b0001";
/// A made-up token: base64, no real key.
const TOKEN: &str = "TWFkZVVwVG9rZW4=";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade-up";

fn team(owner: bool) -> Team {
    Team {
        id: TEAM.to_owned(),
        name: "Alpha".to_owned(),
        group_id: Some("00000000-0000-4000-8000-0000000000aa".to_owned()),
        owner,
        channels: vec![
            TeamChannel {
                id: TEAM.to_owned(),
                name: "General".to_owned(),
                general: true,
                kind: ChannelKind::Standard,
                about: teams_store::ChannelAbout::default(),
                shown: true,
            },
            TeamChannel {
                id: PRIVATE.to_owned(),
                name: "Leads".to_owned(),
                general: false,
                kind: ChannelKind::Private,
                about: teams_store::ChannelAbout::default(),
                shown: true,
            },
        ],
        ..Team::default()
    }
}

fn hook(name: &str, can_manage: bool, picture: bool) -> OutgoingWebhook {
    let bot = if can_manage {
        serde_json::json!({"endpointUrl": "https://hooks.example.test/build", "secret": ""})
    } else {
        serde_json::json!({})
    };
    let url = picture.then(|| format!("https://us-api.asm.skype.com/v1/objects/{HOOK}/views/imgo"));
    let definition = serde_json::json!({
        "id": HOOK, "name": name, "longDescription": "Tells the state of a build.",
        "largeImageUrl": url.unwrap_or_default(), "customBots": [bot],
    });
    OutgoingWebhook::of_definition(TEAM, &definition).unwrap()
}

/// The create's answer for "Build bot", with its token.
fn created_webhook() -> Option<teams_proto::CreatedWebhook> {
    let manifest = WebhookManifest::new_webhook(&WebhookForm::default(), "");
    let answer = serde_json::json!({"id": HOOK, "name": "Build bot", "customBots": [{"secret": TOKEN}]});
    manifest.created(TEAM, answer.to_string().as_bytes())
}

/// The shell, with Manage team's Apps tab open.
fn window(rig: &Rig, owner: bool) -> (Entity<Shell>, &'static mut VisualTestContext) {
    let (shell, cx) = shell_window(rig, owner);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_manage_team(TEAM.to_owned(), ManageTab::Apps, window, cx);
        });
    });
    cx.run_until_parked();
    (shell, cx)
}

fn shell_window(rig: &Rig, owner: bool) -> (Entity<Shell>, &'static mut VisualTestContext) {
    shell_window_of(rig, team(owner))
}

fn shell_window_of(rig: &Rig, team: Team) -> (Entity<Shell>, &'static mut VisualTestContext) {
    rig.cx.update(teams_ui::window::init);
    *rig.core.teams.lock().unwrap() = Some(vec![team]);
    let parts = ShellParts {
        core: rig.cx.read(|cx| rig.bridge.read(cx).core()),
        models: rig.models.clone(),
        settings: rig
            .cx
            .update(|cx| cx.new(|_| SettingsModel::in_memory(Settings::default()))),
        trace: Arc::new(ViewTrace::off()),
    };
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (shell, cx) = app.add_window_view(|window, cx| Shell::new(parts, window, cx));
    cx.run_until_parked();
    (shell, cx)
}

fn dialog(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Entity<WebhookDialog>> {
    cx.update(|_, cx| shell.read(cx).team_dialog().cloned())
        .and_then(|view| view.downcast::<WebhookDialog>().ok())
}

fn problem(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<&'static str> {
    let dialog = dialog(shell, cx)?;
    cx.update(|_, cx| dialog.read(cx).problem())
}

fn picture_problem(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<&'static str> {
    let dialog = dialog(shell, cx)?;
    cx.update(|_, cx| dialog.read(cx).picture_problem())
}

fn can_send(dialog: &Entity<WebhookDialog>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| dialog.update(cx, |dialog, cx| dialog.can_send(cx)))
}

/// "Upload an app"'s menu, then its "Create an outgoing webhook".
fn open_create(cx: &mut VisualTestContext) {
    click(cx, "manage-upload-app");
    click(cx, "manage-create-webhook");
}

fn pictures_asked(rig: &Rig) -> Vec<String> {
    rig.core.webhook_pictures_asked.lock().unwrap().clone()
}

const APPS_OFF: teams_core::Capabilities = teams_core::Capabilities {
    apps: false,
    ..teams_core::Capabilities::ALL
};

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let found = bounds(cx, selector).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_move(found.center(), None, Modifiers::none());
    cx.simulate_click(found.center(), Modifiers::none());
    cx.run_until_parked();
}

fn type_in(cx: &mut VisualTestContext, selector: &str, text: &str) {
    click(cx, selector);
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn writes(rig: &Rig) -> Vec<TeamWrite> {
    rig.core
        .team_writes
        .lock()
        .unwrap()
        .iter()
        .map(|(write, _)| write.clone())
        .collect()
}

#[test]
fn an_owner_is_offered_create_only_while_the_cloud_serves_webhooks() {
    let rig = Rig::start();
    let (_shell, cx) = window(&rig, true);
    assert!(bounds(cx, "manage-create-webhook").is_none(), "in the menu");
    click(cx, "manage-upload-app");
    assert!(bounds(cx, "manage-upload-app-file").is_some(), "the menu's first row");
    assert!(bounds(cx, "manage-create-webhook").is_some());
    click(cx, "manage-upload-app-file");
    assert!(bounds(cx, "webhook-dialog").is_none(), "no upload of an app to a team");

    let rig = Rig::start();
    let (_shell, cx) = window(&rig, false);
    assert!(bounds(cx, "manage-upload-app").is_none(), "a member makes none");

    let rig = Rig::start();
    *rig.core.capabilities.lock().unwrap() = Some(teams_core::Capabilities {
        outgoing_webhooks: false,
        ..teams_core::Capabilities::ALL
    });
    let (_shell, cx) = window(&rig, true);
    assert!(
        bounds(cx, "manage-upload-app").is_none(),
        "an own server that doesn't serve them"
    );

    // an own server that serves webhooks but no app catalogue: the tab shows for the webhooks alone
    let rig = Rig::start();
    *rig.core.capabilities.lock().unwrap() = Some(APPS_OFF);
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    let (_shell, cx) = window(&rig, true);
    assert!(bounds(cx, "manage-tab-apps").is_some());
    assert!(bounds(cx, "manage-upload-app").is_some());
    assert!(bounds(cx, "manage-get-apps").is_none(), "no store to get apps from");
    assert!(bounds(cx, "manage-webhook-0").is_some());
}

#[test]
fn an_http_address_is_not_a_valid_url_and_is_not_sent() {
    let rig = Rig::start();
    let (shell, cx) = window(&rig, true);
    open_create(cx);
    type_in(cx, "webhook-name", "Build bot");
    type_in(cx, "webhook-url", "http://hooks.example.test/build");
    type_in(cx, "webhook-description", "Builds");
    click(cx, "webhook-send");
    assert!(writes(&rig).is_empty(), "an address that isn't HTTPS is not sent");
    assert!(bounds(cx, "webhook-url-problem").is_some(), "its words");
    assert!(bounds(cx, "webhook-url-invalid").is_some(), "its red mark");
    let dialog = dialog(&shell, cx).expect("the dialog");
    let url_problem = cx.update(|_, cx| dialog.update(cx, |dialog, cx| dialog.url_problem(cx)));
    assert_eq!(url_problem, Some(NOT_A_VALID_URL));
    assert!(!can_send(&dialog, cx));
    assert_eq!(problem(&shell, cx), None, "no submit was tried");
    click(cx, "webhook-url");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input("https://hooks.example.test/build");
    assert!(bounds(cx, "webhook-url-valid").is_some());
    assert!(can_send(&dialog, cx));
}

#[test]
fn create_sends_the_form_then_shows_the_token_once_with_copy() {
    let rig = Rig::start();
    let (_shell, cx) = window(&rig, true);
    open_create(cx);
    assert!(bounds(cx, "webhook-dialog").is_some());
    assert!(bounds(cx, "webhook-intro").is_some());
    assert!(bounds(cx, "webhook-send").is_some());
    type_in(cx, "webhook-name", "Build bot");
    assert!(bounds(cx, "webhook-name-valid").is_some(), "a green check");
    type_in(cx, "webhook-url", "https://hooks.example.test/build");
    assert!(bounds(cx, "webhook-url-valid").is_some());
    type_in(cx, "webhook-description", "Builds");
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten {
        created_webhook: created_webhook(),
        ..TeamWritten::default()
    });
    click(cx, "webhook-send");
    assert_eq!(
        writes(&rig),
        [TeamWrite::CreateOutgoingWebhook {
            team: TEAM.to_owned(),
            group: "00000000-0000-4000-8000-0000000000aa".to_owned(),
            form: WebhookForm {
                name: "Build bot".to_owned(),
                callback_url: "https://hooks.example.test/build".to_owned(),
                description: "Builds".to_owned(),
                picture: WebhookPicture::Keep,
            },
        }]
    );
    assert!(bounds(cx, "webhook-token").is_some(), "the token shows");
    assert!(bounds(cx, "webhook-token-title").is_some());
    click(cx, "webhook-token-copy");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(TOKEN));
    // the list the page reads again once the dialog closes
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    click(cx, "webhook-close");
    assert!(bounds(cx, "webhook-dialog").is_none());
    assert!(bounds(cx, "manage-webhook-0").is_some(), "listed once created");
}

#[test]
fn any_refusal_says_teams_words_and_keeps_the_fields() {
    let rig = Rig::start();
    *rig.core.team_refusal.lock().unwrap() = Some("Conflict".to_owned());
    let (shell, cx) = window(&rig, true);
    open_create(cx);
    type_in(cx, "webhook-name", "Build bot");
    type_in(cx, "webhook-url", "https://hooks.example.test/build");
    type_in(cx, "webhook-description", "Builds");
    click(cx, "webhook-send");
    assert_eq!(writes(&rig).len(), 1);
    assert!(bounds(cx, "webhook-problem").is_some());
    assert_eq!(problem(&shell, cx), Some(SUBMIT_FAILED));
    assert!(bounds(cx, "webhook-token").is_none());
    let dialog = dialog(&shell, cx).expect("the dialog stays");
    let values = cx.update(|_, cx| dialog.update(cx, |dialog, cx| dialog.values(cx)));
    assert_eq!(values.0, "Build bot");
    type_in(cx, "webhook-name", "s");
    assert_eq!(problem(&shell, cx), None, "a change clears it");
}

#[test]
fn every_field_is_required_and_an_emptied_one_says_so() {
    let rig = Rig::start();
    let (shell, cx) = window(&rig, true);
    open_create(cx);
    assert!(bounds(cx, "webhook-name-problem").is_none(), "nothing typed yet");
    type_in(cx, "webhook-name", "B");
    cx.simulate_keystrokes("backspace");
    assert!(bounds(cx, "webhook-name-problem").is_some(), "Required");
    let dialog = dialog(&shell, cx).expect("the dialog");
    type_in(cx, "webhook-name", "Build bot");
    type_in(cx, "webhook-url", "https://hooks.example.test/build");
    assert!(!can_send(&dialog, cx), "no description");
    type_in(cx, "webhook-description", "B");
    assert!(can_send(&dialog, cx));
    cx.simulate_keystrokes("backspace");
    assert!(bounds(cx, "webhook-description-problem").is_some(), "Required");
    assert!(!can_send(&dialog, cx));
}

#[test]
fn the_dialog_stays_until_the_create_is_answered_so_the_token_is_not_lost() {
    let rig = Rig::start();
    *rig.core.hold_team_writes.lock().unwrap() = true;
    let (shell, cx) = window(&rig, true);
    open_create(cx);
    type_in(cx, "webhook-name", "Build bot");
    type_in(cx, "webhook-url", "https://hooks.example.test/build");
    type_in(cx, "webhook-description", "Builds");
    click(cx, "webhook-send");
    assert_eq!(writes(&rig).len(), 1);
    click(cx, "webhook-cancel");
    assert!(bounds(cx, "webhook-dialog").is_some(), "Cancel waits for the answer");
    click(cx, "webhook-name");
    cx.simulate_keystrokes("escape");
    assert!(bounds(cx, "webhook-dialog").is_some(), "Escape waits too");
    let dialog = dialog(&shell, cx).expect("the dialog");
    cx.update(|_, cx| dialog.update(cx, WebhookDialog::close));
    assert!(bounds(cx, "webhook-dialog").is_some(), "a close by the code waits too");

    let written = TeamWritten {
        created_webhook: created_webhook(),
        ..TeamWritten::default()
    };
    rig.core.held_team_writes.lock().unwrap().remove(0).send(Ok(written));
    assert!(bounds(cx, "webhook-token").is_some(), "the token shows");
    click(cx, "webhook-close");
    assert!(bounds(cx, "webhook-dialog").is_none());
}

#[test]
fn tab_shift_tab_and_escape_close_a_webhooks_menu() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    let (_shell, cx) = window(&rig, true);
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));
    for key in ["tab", "shift-tab", "escape"] {
        let opener = focused(cx).expect("the keys are in the page");
        click(cx, "manage-webhook-more-0");
        assert!(bounds(cx, "manage-webhook-remove").is_some(), "the row's menu opens");
        cx.simulate_keystrokes(key);
        assert!(bounds(cx, "manage-webhook-remove").is_none(), "{key} closes it");
        let left = focused(cx);
        cx.update(|window, cx| opener.focus(window, cx));
        if key != "escape" {
            cx.simulate_keystrokes(key);
        }
        assert_eq!(left, focused(cx), "{key} goes where it goes from the opener");
        cx.update(|window, cx| opener.focus(window, cx));
    }
}

#[test]
fn a_webhooks_row_shows_its_picture_edit_sends_the_whole_form_and_remove_asks_first() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, true)]);
    rig.core
        .webhook_pictures
        .lock()
        .unwrap()
        .insert(HOOK.to_owned(), PNG.to_vec());
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten::default());
    let (_shell, cx) = window(&rig, true);
    assert!(bounds(cx, "manage-webhook-0").is_some());
    assert_eq!(pictures_asked(&rig), [HOOK], "the row's picture");

    click(cx, "manage-webhook-edit-0");
    assert!(bounds(cx, "webhook-dialog").is_some());
    assert_eq!(pictures_asked(&rig), [HOOK, HOOK], "the dialog's picture");
    assert!(bounds(cx, "webhook-picture").is_some(), "its picture's preview");
    assert!(
        bounds(cx, "webhook-picture-remove").is_none(),
        "Teams' Edit has no Remove of the picture"
    );
    type_in(cx, "webhook-name", "s");
    click(cx, "webhook-send");
    assert_eq!(
        writes(&rig),
        [TeamWrite::ChangeOutgoingWebhook {
            team: TEAM.to_owned(),
            webhook: Box::new(hook("Build bot", true, true)),
            form: WebhookForm {
                name: "Build bots".to_owned(),
                callback_url: "https://hooks.example.test/build".to_owned(),
                description: "Tells the state of a build.".to_owned(),
                picture: WebhookPicture::Keep,
            },
        }],
        "the whole form"
    );
    assert!(bounds(cx, "webhook-dialog").is_none(), "Save closes it");

    rig.core.team_writes.lock().unwrap().clear();
    click(cx, "manage-webhook-more-0");
    click(cx, "manage-webhook-remove");
    assert!(writes(&rig).is_empty(), "it asks first");
    rig.core.outgoing_webhooks.lock().unwrap().clear();
    click(cx, "manage-webhook-remove-confirm");
    assert_eq!(
        writes(&rig),
        [TeamWrite::RemoveApp {
            team: TEAM.to_owned(),
            app: HOOK.to_owned(),
        }]
    );
    assert!(bounds(cx, "manage-webhook-0").is_none());
}

// QA 1351: the picture fills the tile, and Edit opens with no check, as in Teams.
#[test]
fn a_webhooks_picture_fills_its_tile_and_edit_checks_only_a_changed_field() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, true)]);
    rig.core
        .webhook_pictures
        .lock()
        .unwrap()
        .insert(HOOK.to_owned(), PNG.to_vec());
    let (_shell, cx) = window(&rig, true);
    let face = bounds(cx, "webhook-face-36").expect("the picture on the row's tile");
    assert_eq!(face.size, gpui::size(gpui::px(36.0), gpui::px(36.0)));

    click(cx, "manage-webhook-edit-0");
    assert!(bounds(cx, "webhook-name").is_some());
    assert!(bounds(cx, "webhook-name-valid").is_none(), "no check before a change");
    assert!(bounds(cx, "webhook-url-valid").is_none());
    type_in(cx, "webhook-name", "s");
    assert!(bounds(cx, "webhook-name-valid").is_some(), "the changed field's check");
    assert!(bounds(cx, "webhook-url-valid").is_none(), "the other did not change");
}

/// The placeholder Teams names for a webhook without a picture.
const PLACEHOLDER: &str = "https://statics.teams.microsoft.com/evergreen-assets/apps/placeholder_largeimage.png";

#[test]
fn a_webhook_is_listed_among_the_apps_by_name_with_teams_placeholder_and_a_menu_of_remove_alone() {
    let rig = Rig::start();
    let app = |name: &str| teams_proto::InstalledApp {
        id: format!("made-up-{name}"),
        name: name.to_owned(),
        developer: "Made-up maker".to_owned(),
        description: String::new(),
        accent: None,
    };
    *rig.core.team_apps.lock().unwrap() = vec![app("Alpha"), app("Omega")];
    let plain = OutgoingWebhook {
        picture_url: Some(PLACEHOLDER.to_owned()),
        ..hook("build bot", true, false)
    };
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![plain]);
    let placeholder = teams_proto::PastedPicture {
        format: teams_proto::PastedFormat::Png,
        bytes: PNG.to_vec(),
    };
    rig.core
        .app_pictures
        .lock()
        .unwrap()
        .insert(PLACEHOLDER.to_owned(), Arc::new(placeholder));
    let (_shell, cx) = window(&rig, true);
    let mut top = |selector: &str| bounds(cx, selector).expect("a row").top();
    assert!(top("manage-app-0") < top("manage-webhook-0"));
    assert!(top("manage-webhook-0") < top("manage-app-1"));
    click(cx, "manage-webhook-more-0");
    assert!(bounds(cx, "manage-webhook-remove").is_some());
    assert!(bounds(cx, "manage-webhook-edit").is_none(), "a click on the row edits");
    cx.simulate_keystrokes("escape");
    click(cx, "manage-webhook-edit-0");
    assert!(bounds(cx, "webhook-picture").is_some(), "the placeholder's preview");
    assert!(pictures_asked(&rig).is_empty(), "no media object is asked for");
}

#[test]
fn a_webhook_others_manage_has_no_menu_and_the_read_only_mode_offers_nothing() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Lunch", false, false)]);
    let (_shell, cx) = window(&rig, true);
    assert!(bounds(cx, "manage-webhook-0").is_some());
    assert!(bounds(cx, "manage-webhook-more-0").is_none());
    click(cx, "manage-webhook-edit-0");
    assert!(bounds(cx, "webhook-dialog").is_none(), "nor an Edit");

    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    let (_shell, cx) = window(&rig, false);
    assert!(bounds(cx, "manage-webhook-0").is_some());
    assert!(
        bounds(cx, "manage-webhook-more-0").is_none(),
        "only an owner edits or removes"
    );

    let rig = Rig::start();
    *rig.core.read_only.lock().unwrap() = true;
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    let (_shell, cx) = window(&rig, true);
    assert!(bounds(cx, "manage-webhook-0").is_some());
    assert!(bounds(cx, "manage-webhook-more-0").is_none());
    assert!(bounds(cx, "manage-upload-app").is_none());
}

#[test]
fn save_waits_for_the_picked_picture_and_then_sends_it() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("synthetic.png");
    std::fs::write(&file, PNG).unwrap();
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten::default());
    let (shell, cx) = window(&rig, true);
    click(cx, "manage-webhook-edit-0");
    click(cx, "webhook-upload");
    assert!(cx.did_prompt_for_paths());
    type_in(cx, "webhook-name", "s");
    click(cx, "webhook-send");
    let dialog = dialog(&shell, cx).expect("the dialog");
    cx.update(|_, cx| dialog.update(cx, WebhookDialog::send));
    assert!(writes(&rig).is_empty(), "no Save while the picker is open");

    cx.simulate_path_prompt_response(|_| Some(vec![file.clone()]));
    cx.run_until_parked();
    click(cx, "webhook-send");
    assert_eq!(
        writes(&rig),
        [TeamWrite::ChangeOutgoingWebhook {
            team: TEAM.to_owned(),
            webhook: Box::new(hook("Build bot", true, false)),
            form: WebhookForm {
                name: "Build bots".to_owned(),
                callback_url: "https://hooks.example.test/build".to_owned(),
                description: "Tells the state of a build.".to_owned(),
                picture: WebhookPicture::Set(PNG.to_vec()),
            },
        }]
    );
}

// QA 1351: a member of the team sees the webhook, but a click on its row opens nothing, whatever the server lets them
// manage.
#[test]
fn a_click_on_a_members_row_opens_no_edit() {
    for can_manage in [false, true] {
        let rig = Rig::start();
        rig.core
            .outgoing_webhooks
            .lock()
            .unwrap()
            .insert(TEAM.to_owned(), vec![hook("Build bot", can_manage, false)]);
        let (_shell, cx) = window(&rig, false);
        click(cx, "manage-webhook-0");
        assert!(bounds(cx, "webhook-dialog").is_none(), "can_manage: {can_manage}");
        assert!(bounds(cx, "manage-webhook-more-0").is_none());
    }
}

/// Opens the remove question of the only webhook from the keyboard's stop on its "..."; gives that stop.
fn ask_remove_from_the_keyboard(cx: &mut VisualTestContext) -> gpui::FocusHandle {
    click(cx, "manage-app-find");
    // past the row's Edit to its "..."
    cx.update(|window, cx| {
        window.focus_next(cx);
        window.focus_next(cx);
    });
    let more = cx.update(|window, cx| window.focused(cx)).expect("a stop");
    let enter = gpui::Keystroke::parse("enter").unwrap();
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: enter.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    click(cx, "manage-webhook-remove");
    assert!(bounds(cx, "manage-webhook-remove-question").is_some());
    assert!(
        cx.update(|window, _| !more.is_focused(window)),
        "the question takes the keyboard"
    );
    more
}

/// Ctrl+K opens the switcher and closes it again: the shell hears its keys.
fn assert_the_shell_hears_its_keys(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for open in [true, false] {
        cx.simulate_keystrokes("ctrl-k");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| shell.read(cx).switcher().is_some()), open);
    }
}

// QA 1351: Cancel and Escape in the remove question keep the webhook, send nothing and give the keyboard back.
#[test]
fn cancel_and_escape_in_the_remove_question_keep_the_webhook() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    let (shell, cx) = window(&rig, true);
    for escape in [false, true] {
        let more = ask_remove_from_the_keyboard(cx);
        if escape {
            cx.simulate_keystrokes("escape");
        } else {
            click(cx, "manage-webhook-remove-cancel");
        }
        assert!(bounds(cx, "manage-webhook-remove-question").is_none());
        assert!(bounds(cx, "manage-webhook-0").is_some());
        assert!(writes(&rig).is_empty());
        assert!(cx.update(|window, _| more.is_focused(window)), "back on the \"...\"");
        assert_the_shell_hears_its_keys(&shell, cx);
    }
}

#[test]
fn a_confirmed_remove_leaves_the_keyboard_on_the_window() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten::default());
    let (shell, cx) = window(&rig, true);
    ask_remove_from_the_keyboard(cx);
    rig.core.outgoing_webhooks.lock().unwrap().clear();
    click(cx, "manage-webhook-remove-confirm");
    assert!(bounds(cx, "manage-webhook-0").is_none());
    assert_the_shell_hears_its_keys(&shell, cx);
}

/// The Apps tab with 30 apps and a webhook after them, scrolled to its end.
fn at_the_end_of_a_long_list(rig: &Rig) -> &'static mut VisualTestContext {
    *rig.core.team_apps.lock().unwrap() = (0..30)
        .map(|at| teams_proto::InstalledApp {
            id: format!("made-up-{at}"),
            name: format!("App {at:02}"),
            developer: "Made-up maker".to_owned(),
            description: String::new(),
            accent: None,
        })
        .collect();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Zeta bot", true, false)]);
    let (_shell, cx) = window(rig, true);
    let page = bounds(cx, "manage-apps").expect("the tab");
    cx.simulate_mouse_move(page.center(), None, Modifiers::none());
    cx.simulate_event(gpui::ScrollEvent {
        position: page.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(-5000.0))),
        ..gpui::ScrollEvent::default()
    });
    cx
}

// QA 1351: the question is in the middle of the window, also from the last rows of a long list.
#[test]
fn the_remove_question_of_the_last_rows_is_in_sight() {
    let rig = Rig::start();
    let cx = at_the_end_of_a_long_list(&rig);
    let page = bounds(cx, "manage-apps").expect("the tab");
    let middle = cx.update(|window, _| gpui::Bounds::new(gpui::Point::default(), window.viewport_size()).center());
    for (kind, last) in [("webhook", 0), ("app", 29)] {
        let row = bounds(cx, &format!("manage-{kind}-{last}")).expect("a last row");
        assert!(page.contains(&row.center()), "scrolled to it: {row:?} in {page:?}");
        click(cx, &format!("manage-{kind}-more-{last}"));
        click(cx, &format!("manage-{kind}-remove"));
        let question = bounds(cx, &format!("manage-{kind}-remove-question")).expect("the question");
        let off = question.center() - middle;
        assert!(
            off.x.abs() <= gpui::px(1.0) && off.y.abs() <= gpui::px(1.0),
            "{kind}: {question:?} around {middle:?}"
        );
        cx.simulate_keystrokes("escape");
        assert!(bounds(cx, &format!("manage-{kind}-remove-question")).is_none());
    }
    assert!(writes(&rig).is_empty(), "Escape sends nothing");
}

// QA 1351: the token shows after the create only. The row of the new webhook, whose listing has no token, opens Edit,
// and Save goes without one.
#[test]
fn the_token_shows_one_time_and_an_edit_goes_without_it() {
    let rig = Rig::start();
    let (shell, cx) = window(&rig, true);
    open_create(cx);
    type_in(cx, "webhook-name", "Build bot");
    type_in(cx, "webhook-url", "https://hooks.example.test/build");
    type_in(cx, "webhook-description", "Builds");
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten {
        created_webhook: created_webhook(),
        ..TeamWritten::default()
    });
    click(cx, "webhook-send");
    assert!(bounds(cx, "webhook-token").is_some());
    assert!(
        bounds(cx, "webhook-name").is_none(),
        "a dialog of its own, not the form"
    );
    let listed = hook("Build bot", true, false);
    assert!(listed.token.is_none(), "the list gives no token");
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![listed]);
    click(cx, "webhook-close");
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten::default());
    rig.core.team_writes.lock().unwrap().clear();

    click(cx, "manage-webhook-0");
    assert!(bounds(cx, "webhook-dialog").is_some(), "a click on the row edits");
    assert!(bounds(cx, "webhook-token").is_none());
    type_in(cx, "webhook-description", "!");
    click(cx, "webhook-send");
    let written = writes(&rig);
    let [TeamWrite::ChangeOutgoingWebhook { webhook, .. }] = written.as_slice() else {
        panic!("an edit: {written:?}");
    };
    assert!(webhook.token.is_none(), "the edit carries no token");
    assert!(dialog(&shell, cx).is_none(), "Save closes it and shows no token");
}

// QA 412: an archived team's owner gets no Create, and no Edit or Remove on a webhook the server lets them manage.
#[test]
fn an_archived_team_offers_no_create_and_no_edit_or_remove() {
    let rig = Rig::start();
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, false)]);
    let archived = Team {
        archived: true,
        ..team(true)
    };
    let (shell, cx) = shell_window_of(&rig, archived);
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.open_manage_team(TEAM.to_owned(), ManageTab::Apps, window, cx);
        });
    });
    assert!(bounds(cx, "manage-webhook-0").is_some(), "the webhook is still listed");
    assert!(bounds(cx, "manage-upload-app").is_none());
    assert!(bounds(cx, "manage-webhook-more-0").is_none());
}

/// The dialog's Upload, answered with `file`.
fn upload(cx: &mut VisualTestContext, file: &std::path::Path) {
    click(cx, "webhook-upload");
    assert!(cx.did_prompt_for_paths());
    let file = file.to_owned();
    cx.simulate_path_prompt_response(move |_| Some(vec![file]));
    cx.run_until_parked();
}

// QA 412: a picture that is not a PNG, or one over 30 KB, is refused when chosen and never sent.
#[test]
fn a_wrong_or_too_big_picture_is_refused_with_words_and_not_sent() {
    let directory = tempfile::tempdir().unwrap();
    let gif = directory.path().join("synthetic.gif");
    std::fs::write(&gif, b"GIF89a made-up").unwrap();
    let jpeg = directory.path().join("synthetic.jpg");
    std::fs::write(&jpeg, b"\xff\xd8\xff\xe0 made-up").unwrap();
    let big = directory.path().join("big.png");
    std::fs::write(&big, [PNG, &vec![0; 30 * 1024]].concat()).unwrap();
    let small = directory.path().join("synthetic.png");
    std::fs::write(&small, PNG).unwrap();
    let rig = Rig::start();
    *rig.core.team_written.lock().unwrap() = Some(TeamWritten::default());
    let (shell, cx) = window(&rig, true);
    open_create(cx);
    type_in(cx, "webhook-name", "Build bot");
    type_in(cx, "webhook-url", "https://hooks.example.test/build");
    type_in(cx, "webhook-description", "Builds");

    upload(cx, &gif);
    assert_eq!(picture_problem(&shell, cx), Some(PICTURE_NOT_PNG));
    assert!(bounds(cx, "webhook-picture-problem").is_some());
    upload(cx, &jpeg);
    assert_eq!(picture_problem(&shell, cx), Some(PICTURE_NOT_PNG), "a JPEG too");
    upload(cx, &big);
    assert_eq!(picture_problem(&shell, cx), Some(PICTURE_TOO_BIG));
    assert!(
        bounds(cx, "webhook-picture").is_none(),
        "no preview of a refused picture"
    );
    upload(cx, &small);
    assert_eq!(picture_problem(&shell, cx), None);
    assert!(bounds(cx, "webhook-picture").is_some(), "the chosen picture's preview");
    assert!(bounds(cx, "webhook-file-name").is_some());
    upload(cx, &big);

    click(cx, "webhook-send");
    let sent = writes(&rig);
    assert_eq!(sent.len(), 1, "{sent:?}");
    let TeamWrite::CreateOutgoingWebhook { form, .. } = &sent[0] else {
        panic!("not a create: {sent:?}");
    };
    assert!(
        form.picture == WebhookPicture::Set(PNG.to_vec()),
        "a refused picture is not sent; the one taken before it is"
    );
}

fn message(id: i64, sender: &str, name: &str) -> teams_store::Message {
    teams_store::Message {
        conversation_id: TEAM.to_owned(),
        id: id.to_string(),
        version: 1,
        client_message_id: None,
        sender: Some(sender.to_owned()),
        sender_name: Some(name.to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: "<p>made up</p>".to_owned(),
        properties: None,
        arrival_time: id,
        compose_time: Some(id),
        edit_time: None,
        delete_time: None,
    }
}

/// A channel of the team opened without Manage team, so only the channel's own read makes the webhook known.
fn in_channel(served: teams_core::Capabilities, channel: &str) -> (Rig, Entity<Shell>, &'static mut VisualTestContext) {
    let rig = Rig::start();
    *rig.core.capabilities.lock().unwrap() = Some(served);
    rig.core
        .outgoing_webhooks
        .lock()
        .unwrap()
        .insert(TEAM.to_owned(), vec![hook("Build bot", true, true)]);
    rig.core
        .webhook_pictures
        .lock()
        .unwrap()
        .insert(HOOK.to_owned(), PNG.to_vec());
    rig.core.messages.lock().unwrap().insert(
        channel.to_owned(),
        vec![
            message(100, &format!("28:{HOOK}"), "Build bot"),
            message(101, common::LAB_B, "Lab Bee"),
        ],
    );
    let (shell, cx) = shell_window(&rig, true);
    let channel = channel.to_owned();
    cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_channel_id(channel, window, cx)));
    cx.run_until_parked();
    (rig, shell, cx)
}

fn posts_box(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Entity<teams_ui::compose::Compose> {
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel");
    cx.update(|_, cx| channel.read(cx).posts().read(cx).compose().clone())
}

#[test]
fn a_webhooks_reply_carries_its_name_picture_and_the_app_mark() {
    for served in [teams_core::Capabilities::ALL, APPS_OFF] {
        let (rig, _shell, cx) = in_channel(served, TEAM);
        assert!(bounds(cx, "app-mark-100").is_some(), "the webhook's message");
        assert!(bounds(cx, "app-mark-101").is_none(), "a person's");
        assert!(pictures_asked(&rig).iter().any(|asked| asked == HOOK), "its picture");
    }
}

fn offered(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> (Entity<teams_ui::compose::Compose>, Vec<String>) {
    let compose = posts_box(shell, cx);
    let offered = offered_in(&compose, cx);
    (compose, offered)
}

/// What the picker of `compose` offers for `@Bu`.
fn offered_in(compose: &Entity<teams_ui::compose::Compose>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, cx| compose.update(cx, |compose, cx| compose.focus(window, cx)));
    cx.simulate_input("Ship it? @Bu");
    cx.run_until_parked();
    cx.update(|_, cx| {
        compose
            .read(cx)
            .picker()
            .map(|picker| {
                picker
                    .matches
                    .iter()
                    .map(|candidate| candidate.name.to_string())
                    .collect()
            })
            .unwrap_or_default()
    })
}

// QA 1351: a reply in a thread mentions the webhook as a post does.
#[test]
fn a_threads_picker_offers_the_webhook_and_the_reply_mentions_it() {
    let (rig, shell, cx) = in_channel(teams_core::Capabilities::ALL, TEAM);
    let channel = cx
        .update(|_, cx| shell.read(cx).channel().cloned())
        .expect("the channel");
    cx.update(|window, cx| {
        channel.update(cx, |channel, cx| channel.open_thread("101".to_owned(), window, cx));
    });
    cx.run_until_parked();
    let compose = cx
        .update(|_, cx| {
            let thread = channel.read(cx).thread().map(|(_, view)| view.clone())?;
            Some(thread.read(cx).compose().clone())
        })
        .expect("the thread");
    assert_eq!(offered_in(&compose, cx), ["Build bot"]);
    assert!(bounds(cx, "mention-bot").is_some(), "its row in the picker");
    let face = bounds(cx, "webhook-face-28").expect("its picture on the picker's tile");
    assert_eq!(
        face.size,
        gpui::size(gpui::px(28.0), gpui::px(28.0)),
        "it fills the tile"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let actions = std::mem::take(&mut *rig.core.actions.lock().unwrap());
    let Some(teams_core::Action::Send { conversation, text }) = actions.first() else {
        panic!("a reply: {actions:?}");
    };
    assert_eq!(conversation, &format!("{TEAM};messageid=101"));
    assert!(text.participants().contains(&teams_proto::Mri::new(HOOK)));
}

#[test]
fn a_private_channels_picker_offers_no_webhook() {
    let (_rig, shell, cx) = in_channel(teams_core::Capabilities::ALL, PRIVATE);
    let (_, offered) = offered(&shell, cx);
    assert!(offered.is_empty(), "{offered:?}");
}

#[test]
fn the_channels_picker_offers_no_webhook_where_the_server_serves_none() {
    let unserved = teams_core::Capabilities {
        outgoing_webhooks: false,
        ..teams_core::Capabilities::ALL
    };
    let (_rig, shell, cx) = in_channel(unserved, TEAM);
    let (_, offered) = offered(&shell, cx);
    assert!(offered.is_empty(), "{offered:?}");
}

#[test]
fn the_channels_picker_offers_the_teams_webhook_without_the_app_catalogue() {
    let (_rig, shell, cx) = in_channel(APPS_OFF, TEAM);
    let (_, offered) = offered(&shell, cx);
    assert_eq!(offered, ["Build bot"]);
}

#[test]
fn the_channels_picker_offers_the_teams_webhook_and_mentions_it_by_its_id() {
    let (rig, shell, cx) = in_channel(teams_core::Capabilities::ALL, TEAM);
    let (_, offered) = offered(&shell, cx);
    assert_eq!(offered, ["Build bot"]);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let actions = std::mem::take(&mut *rig.core.actions.lock().unwrap());
    let Some(teams_core::Action::Send { text, .. }) = actions.first() else {
        panic!("a post: {actions:?}");
    };
    assert!(text.bots().is_empty(), "a webhook is no app's bot");
    assert!(text.participants().contains(&teams_proto::Mri::new(HOOK)));
}
