//! Synthetic channel menu/management interactions. No tenant or network writes occur in this test process.
#![cfg(test)]
#[expect(dead_code, reason = "shared view-test rig")]
mod common;
use common::{LAB_A, LAB_B, Rig};
use gpui::{
    AppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext,
};
use std::sync::Arc;
use teams_proto::{ChannelChange, ChannelData, ChannelSectionAction, EmailSenders, OwnTeamView, TeamWrite};
use teams_store::{ChannelKind, Team, TeamChannel};
use teams_ui::{
    ViewTrace,
    channel_menu::ChannelChoice,
    settings::{Settings, SettingsModel},
    shell::{Shell, ShellParts},
    window::KitRoot,
};
const TEAM: &str = "19:synthetic-team@thread.tacv2";
const CHANNEL: &str = "19:synthetic-channel@thread.tacv2";
fn team() -> Team {
    Team {
        id: TEAM.to_owned(),
        name: "Synthetic team".to_owned(),
        owner: true,
        group_id: Some("synthetic-group".to_owned()),
        channels: vec![
            TeamChannel {
                id: TEAM.to_owned(),
                name: "General".to_owned(),
                general: true,
                kind: ChannelKind::Standard,
                shown: true,
                about: teams_store::ChannelAbout::default(),
            },
            TeamChannel {
                id: CHANNEL.to_owned(),
                name: "Synthetic channel".to_owned(),
                general: false,
                kind: ChannelKind::Standard,
                shown: true,
                about: teams_store::ChannelAbout::default(),
            },
        ],
        ..Team::default()
    }
}
fn shell(rig: &Rig) -> (Entity<Shell>, &'static mut VisualTestContext) {
    with_team(rig, team())
}
fn with_team(rig: &Rig, team: Team) -> (Entity<Shell>, &'static mut VisualTestContext) {
    let parts = shell_parts(rig, team);
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (view, cx) = app.add_window_view(|window, cx| Shell::new(parts, window, cx));
    cx.run_until_parked();
    (view, cx)
}
/// The shell in the kit's root, as the app has it: the root binds Tab to the window's stops.
fn keyboard_shell(rig: &Rig) -> (Entity<Shell>, &'static mut VisualTestContext) {
    let parts = shell_parts(rig, team());
    let app: &'static mut TestAppContext = Box::leak(Box::new(rig.cx.clone()));
    let (root, cx) = app.add_window_view(|window, cx| {
        let shell = cx.new(|cx| Shell::new(parts, window, cx));
        KitRoot::new(shell, window, cx)
    });
    let shell = cx.update(|_, cx| root.read(cx).view().clone().downcast::<Shell>().unwrap());
    cx.run_until_parked();
    (shell, cx)
}
fn shell_parts(rig: &Rig, team: Team) -> ShellParts {
    rig.cx.update(teams_ui::window::init);
    *rig.core.teams.lock().unwrap() = Some(vec![team]);
    *rig.core.team_written.lock().unwrap() = Some(teams_core::TeamWritten::default());
    ShellParts {
        core: rig.cx.read(|cx| rig.bridge.read(cx).core()),
        models: rig.models.clone(),
        settings: rig
            .cx
            .update(|cx| cx.new(|_| SettingsModel::in_memory(Settings::default()))),
        trace: Arc::new(ViewTrace::off()),
    }
}
fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}
fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = bounds(cx, selector).unwrap_or_else(|| panic!("{selector} drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}
fn open(shell: &Entity<Shell>, choice: ChannelChoice, cx: &mut VisualTestContext) {
    let team = team();
    let channel = team.channels[1].clone();
    cx.update(|window, cx| {
        shell.update(cx, |shell, cx| {
            shell.channel_chosen(&team, &channel, choice, window, cx);
        });
    });
    cx.run_until_parked();
}
#[test]
fn ellipsis_offers_reference_actions_and_does_not_open_the_channel() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    click(cx, "channel-more-1");
    for action in [
        "notifications",
        "hide",
        "edit",
        "manage",
        "copy-link",
        "email",
        "workflows",
        "archive",
        "delete",
    ] {
        assert!(bounds(cx, &format!("channel-{action}-1")).is_some(), "{action} shown");
    }
    assert!(rig.core.team_writes.lock().unwrap().is_empty());
    assert!(rig.core.synced.lock().unwrap().is_empty());
    click(cx, "channel-edit-1");
    assert!(bounds(cx, "channel-management-name").is_some());
    assert!(cx.update(|_, cx| shell.read(cx).team_dialog().is_some()));
}
#[test]
fn archive_and_delete_are_confirmed_and_cancel_writes_nothing() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Archive, cx);
    assert!(rig.core.team_writes.lock().unwrap().is_empty());
    click(cx, "channel-management-cancel");
    assert!(rig.core.team_writes.lock().unwrap().is_empty());
    open(&shell, ChannelChoice::Delete, cx);
    click(cx, "channel-management-save");
    assert!(
        rig.core.team_writes.lock().unwrap().is_empty(),
        "delete requires acknowledgement"
    );
    click(cx, "channel-delete-confirm");
    click(cx, "channel-management-save");
    let writes = rig.core.team_writes.lock().unwrap();
    assert!(
        matches!(&writes[0].0,TeamWrite::Channel(write)if write.target.channel==CHANNEL&&write.action==ChannelChange::Delete)
    );
}
#[test]
fn notification_choices_reach_own_properties_and_failed_reads_cannot_be_saved() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Notifications, cx);
    choose_level(cx, "banner");
    click(cx, "channel-management-save");
    let views = rig.core.team_views.lock().unwrap();
    assert!(views.iter().any(|request|matches!(request,OwnTeamView::ChannelProperty{channel,property:teams_proto::ChannelOwnProperty::Notifications,value}if channel==CHANNEL&&value.contains("\"dskNotif\":\"On\""))));
    drop(views);
    rig.core
        .channel_data_errors
        .lock()
        .unwrap()
        .insert(format!("preferences:{CHANNEL}"));
    open(&shell, ChannelChoice::Notifications, cx);
    assert!(bounds(cx, "channel-management-error").is_some());
    let before = rig.core.team_views.lock().unwrap().len();
    click(cx, "channel-management-save");
    assert_eq!(rig.core.team_views.lock().unwrap().len(), before);
}
#[test]
fn read_only_menu_and_dialog_never_offer_writes() {
    let rig = Rig::start();
    *rig.core.read_only.lock().unwrap() = true;
    let (shell, cx) = shell(&rig);
    click(cx, "channel-more-1");
    assert!(bounds(cx, "channel-copy-link-1").is_some());
    assert!(bounds(cx, "channel-delete-1").is_none());
    click(cx, "channel-manage-1");
    assert!(bounds(cx, "channel-management-save").is_none());
    assert!(rig.core.team_writes.lock().unwrap().is_empty());
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| shell.read(cx).team_dialog().is_none()));
}

fn type_in(cx: &mut VisualTestContext, selector: &str, text: &str) {
    click(cx, selector);
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn member(mri: &str, owner: bool) -> teams_core::TeamMember {
    teams_core::TeamMember {
        mri: mri.into(),
        name: if owner { "Synthetic owner" } else { "Synthetic member" }.into(),
        email: None,
        title: None,
        location: None,
        owner,
        guest: false,
        moderator: false,
    }
}
fn private_team() -> Team {
    let mut team = team();
    team.about.tenant = "synthetic-tenant".into();
    team.channels[1].kind = ChannelKind::Private;
    team.channels[1].about.owner = true;
    team.channels[1].about.group = Some("synthetic-private-group".into());
    team
}

#[test]
fn moderation_toggles_and_notification_options_reach_their_domain_operations() {
    let rig = Rig::start();
    *rig.core.team_roster.lock().unwrap() = vec![member(LAB_A, true), member(LAB_B, false)];
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Manage, cx);
    for selector in [
        "channel-moderation-on",
        "channel-moderation-replies",
        "channel-moderation-pins",
        "channel-moderation-bots",
        "channel-moderation-connectors",
    ] {
        click(cx, selector);
    }
    click(cx, "channel-management-save");
    let writes = rig.core.team_writes.lock().unwrap();
    let TeamWrite::Channel(write) = &writes[0].0 else {
        panic!("channel settings")
    };
    let ChannelChange::Settings(settings) = &write.action else {
        panic!("moderation settings")
    };
    assert_eq!(settings["postPermissions"], 1);
    assert_eq!(settings["allowReplies"], 1);
    assert_eq!(settings["allowPinPosts"], 1);
    assert_eq!(settings["allowBotsPost"], 0);
    assert_eq!(settings["allowConnectorsPost"], 0);
    drop(writes);
    open(&shell, ChannelChoice::Notifications, cx);
    choose_level(cx, "activity");
    click(cx, "channel-notification-replies");
    click(cx, "channel-notification-follow");
    click(cx, "channel-management-save");
    assert_eq!(rig.core.team_views.lock().unwrap().len(), 2);
}

/// Opens the notification level's dropdown and chooses `key`'s row.
fn choose_level(cx: &mut VisualTestContext, key: &str) {
    click(cx, "channel-notification-level");
    click(cx, &format!("channel-notification-level-{key}"));
}

/// The value of the account's own `property` each request sent sets, in order.
fn own_values(rig: &Rig, property: teams_proto::ChannelOwnProperty) -> Vec<String> {
    rig.core
        .team_views
        .lock()
        .unwrap()
        .iter()
        .filter_map(|request| match request {
            OwnTeamView::ChannelProperty {
                channel,
                property: sent,
                value,
            } if channel == CHANNEL && *sent == property => Some(value.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn notification_settings_save_what_teams_writes_and_reopen_showing_the_saved_choice() {
    use teams_proto::ChannelOwnProperty::{Alerts, FollowAll, Notifications};
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Notifications, cx);
    // nothing changed yet: Save is offered but sends nothing, as Teams' is greyed out
    click(cx, "channel-management-save");
    assert!(rig.core.team_views.lock().unwrap().is_empty());
    // Off keeps "Include thread replies" unavailable, as Teams does
    click(cx, "channel-notification-replies");
    click(cx, "channel-management-save");
    assert!(rig.core.team_views.lock().unwrap().is_empty());
    choose_level(cx, "banner");
    click(cx, "channel-notification-replies");
    click(cx, "channel-notification-follow");
    click(cx, "channel-management-save");
    assert!(own_values(&rig, Alerts).is_empty(), "Teams' dialog never writes alerts");
    let follow = own_values(&rig, FollowAll);
    assert!(
        matches!(&follow[..], [time] if time.len() >= 13 && time.bytes().all(|b| b.is_ascii_digit())),
        "follow is the time it was turned on: {follow:?}"
    );
    let saved = own_values(&rig, Notifications);
    let settings: serde_json::Value = serde_json::from_str(&saved[0]).unwrap();
    assert_eq!(
        settings,
        serde_json::json!({"allNewPosts": "On", "dskNotif": "On", "includeReplies": true})
    );
    assert!(
        cx.update(|_, cx| shell.read(cx).team_dialog().is_none()),
        "a confirmed save closes the dialog"
    );
    // the service now answers with what was saved: reopened, the dialog shows it and offers no save until a change
    rig.core.channel_data.lock().unwrap().insert(
        format!("preferences:{CHANNEL}"),
        ChannelData(serde_json::json!({"id": CHANNEL, "properties": {
            "followAllRc": follow[0], "channelNotificationSettings": saved[0]}})),
    );
    open(&shell, ChannelChoice::Notifications, cx);
    rig.core.team_views.lock().unwrap().clear();
    click(cx, "channel-management-save");
    assert!(rig.core.team_views.lock().unwrap().is_empty(), "reopened unchanged");
    choose_level(cx, "off");
    click(cx, "channel-notification-follow");
    click(cx, "channel-management-save");
    assert_eq!(
        own_values(&rig, FollowAll),
        [String::new()],
        "unfollowing empties the time"
    );
    let settings: serde_json::Value = serde_json::from_str(&own_values(&rig, Notifications)[0]).unwrap();
    assert_eq!(
        settings,
        serde_json::json!({"allNewPosts": "Off", "includeReplies": false})
    );
}

#[test]
fn go_to_settings_opens_the_notifications_page() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Notifications, cx);
    click(cx, "channel-notification-settings-link");
    assert!(cx.update(|_, cx| shell.read(cx).team_dialog().is_none()));
    assert!(
        bounds(cx, "notifications-mentions").is_some(),
        "the Notifications page is shown"
    );
    assert_eq!(
        cx.update(|_, cx| shell.read(cx).settings_view().read(cx).page()),
        teams_ui::settings_view::Page::Notifications
    );
    assert!(rig.core.team_views.lock().unwrap().is_empty());
}

#[test]
fn editing_a_private_channel_keeps_its_provisioning_identity_and_validates_user_input() {
    let rig = Rig::start();
    let (shell, cx) = with_team(&rig, private_team());
    open(&shell, ChannelChoice::Edit, cx);
    type_in(cx, "channel-management-name", "General");
    assert!(bounds(cx, "channel-management-validation").is_some());
    click(cx, "channel-management-save");
    assert!(rig.core.team_writes.lock().unwrap().is_empty());
    type_in(cx, "channel-management-name", "  Release planning  ");
    type_in(cx, "channel-management-description", "A synthetic description");
    click(cx, "channel-management-save");
    let writes = rig.core.team_writes.lock().unwrap();
    assert!(
        matches!(&writes[0].0, TeamWrite::Channel(write) if write.target.channel_group.as_deref() == Some("OID:synthetic-private-group@synthetic-tenant") && matches!(&write.action, ChannelChange::Edit { name, description } if name == "Release planning" && description == "A synthetic description"))
    );
}

#[test]
fn private_members_search_add_roles_and_confirmed_removal_use_the_channel_group() {
    let rig = Rig::start();
    *rig.core.team_roster.lock().unwrap() = vec![member(LAB_A, true), member(LAB_B, false)];
    *rig.core.team_found.lock().unwrap() = vec![teams_proto::TeamPerson {
        mri: "8:orgid:00000000-0000-4000-8000-00000000000c".into(),
        name: "Synthetic new person".into(),
        email: None,
        job_title: None,
    }];
    let (shell, cx) = with_team(&rig, private_team());
    open(&shell, ChannelChoice::Manage, cx);
    assert!(
        bounds(cx, "channel-member-remove-0").is_none(),
        "last owner is protected"
    );
    type_in(cx, "channel-member-search", "Synthetic");
    click(cx, "channel-member-find");
    click(cx, "channel-member-add-0");
    click(cx, "channel-member-role-1");
    click(cx, "channel-member-remove-1");
    click(cx, "channel-member-remove-cancel");
    let before = rig.core.team_writes.lock().unwrap().len();
    click(cx, "channel-member-remove-1");
    click(cx, "channel-member-remove-confirm");
    let writes = rig.core.team_writes.lock().unwrap();
    assert_eq!(writes.len(), before + 1);
    assert!(writes.iter().all(|(write,_)| matches!(write, TeamWrite::Channel(write) if write.target.channel_group.as_deref() == Some("OID:synthetic-private-group@synthetic-tenant"))));
    assert!(writes.iter().any(|(write,_)| matches!(write, TeamWrite::Channel(write) if matches!(&write.action, ChannelChange::UpdateMember { mri, owner:true } if mri == LAB_B))));
}

#[test]
fn failed_member_changes_remain_visible_and_refresh_never_repeats_the_write() {
    let rig = Rig::start();
    *rig.core.team_roster.lock().unwrap() = vec![member(LAB_A, true), member(LAB_B, false)];
    let (shell, cx) = with_team(&rig, private_team());
    *rig.core.team_written.lock().unwrap() = None;
    open(&shell, ChannelChoice::Manage, cx);
    click(cx, "channel-member-role-1");
    assert!(bounds(cx, "channel-management-error").is_some());
    click(cx, "channel-management-reload");
    assert_eq!(rig.core.team_writes.lock().unwrap().len(), 1);
    click(cx, "channel-management-close");
    *rig.core.read_only.lock().unwrap() = true;
    open(&shell, ChannelChoice::Manage, cx);
    assert!(bounds(cx, "channel-member-role-1").is_none());
    assert!(bounds(cx, "channel-member-remove-1").is_none());
}

#[test]
fn standard_channel_moderators_and_custom_sections_are_account_scoped() {
    let rig = Rig::start();
    *rig.core.team_roster.lock().unwrap() = vec![member(LAB_A, true), member(LAB_B, false)];
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Manage, cx);
    click(cx, "channel-manage-members");
    click(cx, "channel-member-moderator-1");
    assert!(
        matches!(&rig.core.team_writes.lock().unwrap()[0].0, TeamWrite::Channel(write) if matches!(&write.action, ChannelChange::Moderator { mri, moderator:true } if mri == LAB_B))
    );
    click(cx, "channel-manage-settings");
    click(cx, "channel-management-close");
    open(&shell, ChannelChoice::NewSection, cx);
    type_in(cx, "channel-management-name", "  Release work  ");
    click(cx, "channel-management-save");
    assert!(
        matches!(&rig.core.section_actions.lock().unwrap()[0], ChannelSectionAction::Create { channel, name } if channel == CHANNEL && name == "Release work")
    );
}

fn section_rig() -> Rig {
    let rig = Rig::start();
    rig.core.channel_data.lock().unwrap().insert("sections".into(), ChannelData(serde_json::json!({
        "isPartialResponse":false,"folderHierarchyVersion":7,"conversationFolderOrder":["favorites","release"],
        "conversationFolders":[
            {"id":"favorites","name":"Favorites","folderType":"Favorites","conversationFolderItems":[]},
            {"id":"release","name":"Release work","folderType":"UserDefined","isExpanded":true,"conversationFolderItems":[{"conversationId":CHANNEL}]}
        ]
    })));
    rig
}

#[test]
fn custom_section_pointer_and_keyboard_folding_persist_the_choice_and_failed_writes_roll_back() {
    let rig = section_rig();
    let (shell, cx) = shell(&rig);
    assert!(bounds(cx, "channel-section-release").is_some());
    assert!(bounds(cx, "channel-row-1").is_some());
    click(cx, "channel-section-release");
    assert!(bounds(cx, "channel-row-1").is_none());
    click(cx, "channel-section-release");
    assert!(bounds(cx, "channel-row-1").is_some());
    assert!(
        matches!(rig.core.section_actions.lock().unwrap().last(), Some(ChannelSectionAction::Expanded { section, expanded:true }) if section == "release")
    );
    *rig.core.stopped.lock().unwrap() = true;
    click(cx, "channel-section-release");
    assert!(
        bounds(cx, "channel-row-1").is_some(),
        "a refused preference restores the displayed expansion"
    );
    *rig.core.stopped.lock().unwrap() = false;
    let sidebar = cx.update(|_, cx| shell.read(cx).sidebar().clone());
    cx.update(|window, cx| sidebar.update(cx, |sidebar, cx| sidebar.focus_list(window, cx)));
    cx.simulate_keystrokes("home left");
    assert!(bounds(cx, "channel-row-1").is_none());
    cx.simulate_keystrokes("right");
    assert!(bounds(cx, "channel-row-1").is_some());
    let writes = rig.core.section_actions.lock().unwrap().len();
    *rig.core.read_only.lock().unwrap() = true;
    click(cx, "channel-section-release");
    assert!(bounds(cx, "channel-row-1").is_none());
    assert_eq!(
        rig.core.section_actions.lock().unwrap().len(),
        writes,
        "read-only folding is local"
    );
}

fn open_move_menu(cx: &mut VisualTestContext) {
    click(cx, "channel-more-1");
    cx.simulate_keystrokes("down down right");
    if bounds(cx, "channel-section-1-0").is_none() {
        cx.simulate_keystrokes("left");
    }
    assert!(bounds(cx, "channel-section-1-0").is_some());
}
#[test]
fn channel_move_submenu_preserves_current_section_and_moves_only_on_an_explicit_other_choice() {
    let rig = section_rig();
    let (_shell, cx) = shell(&rig);
    open_move_menu(cx);
    click(cx, "channel-section-1-1");
    assert!(
        rig.core.section_actions.lock().unwrap().is_empty(),
        "current section is no write"
    );
    open_move_menu(cx);
    click(cx, "channel-section-1-0");
    assert!(
        matches!(rig.core.section_actions.lock().unwrap().last(), Some(ChannelSectionAction::Move { channel, section }) if channel == CHANNEL && section == "favorites")
    );
    assert!(
        rig.core.team_writes.lock().unwrap().is_empty(),
        "a section move is an own preference"
    );
}

#[test]
fn standard_channel_moderators_are_read_from_the_selected_channel_and_refresh_after_changes() {
    let rig = Rig::start();
    *rig.core.team_roster.lock().unwrap() = vec![member(LAB_A, true), member(LAB_B, false)];
    let mut moderator = member(LAB_B, false);
    moderator.moderator = true;
    rig.core
        .team_rosters
        .lock()
        .unwrap()
        .insert(CHANNEL.to_owned(), vec![moderator]);
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Manage, cx);
    click(cx, "channel-manage-members");
    rig.core
        .team_rosters
        .lock()
        .unwrap()
        .insert(CHANNEL.to_owned(), vec![member(LAB_B, false)]);
    click(cx, "channel-member-moderator-1");
    assert!(
        matches!(&rig.core.team_writes.lock().unwrap()[0].0, TeamWrite::Channel(write)
        if write.target.channel == CHANNEL && matches!(&write.action, ChannelChange::Moderator { mri, moderator:false } if mri == LAB_B))
    );
    rig.core
        .team_rosters
        .lock()
        .unwrap()
        .insert(CHANNEL.to_owned(), vec![member(LAB_B, false)]);
    click(cx, "channel-member-moderator-1");
    assert!(
        matches!(&rig.core.team_writes.lock().unwrap()[1].0, TeamWrite::Channel(write)
        if matches!(&write.action, ChannelChange::Moderator { moderator:true, .. }))
    );
}

fn dialog_open(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.update(|_, cx| shell.read(cx).team_dialog().is_some())
}

fn email_writes(rig: &Rig) -> Vec<ChannelChange> {
    rig.core
        .team_writes
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(write, _)| match write {
            TeamWrite::Channel(write) => Some(write.action.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn copy_gives_the_address_as_teams_shows_it_and_closes() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-address").is_some());
    assert!(
        bounds(cx, "channel-management-save").is_none(),
        "Save only with the advanced settings open"
    );
    click(cx, "channel-email-copy");
    assert_eq!(
        rig.cx.read(|cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        "Synthetic channel - Synthetic team <synthetic-channel@example.invalid>"
    );
    assert!(!dialog_open(&shell, cx));
    assert!(email_writes(&rig).is_empty());
}

#[test]
fn allowed_senders_need_valid_domains_and_save_closes_the_dialog() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    click(cx, "channel-email-settings");
    assert!(bounds(cx, "channel-email-copy").is_none(), "Save takes Copy's place");
    click(cx, "channel-email-allowed-anyone");
    click(cx, "channel-email-allowed-domains");
    assert!(
        bounds(cx, "channel-management-validation").is_none(),
        "an empty box says nothing yet"
    );
    type_in(cx, "channel-email-domains", "bad domain");
    assert!(bounds(cx, "channel-management-validation").is_some());
    click(cx, "channel-management-save");
    assert!(email_writes(&rig).is_empty());
    type_in(cx, "channel-email-domains", "EXAMPLE.TEST, another.example");
    assert!(bounds(cx, "channel-management-validation").is_none());
    click(cx, "channel-management-save");
    assert_eq!(
        email_writes(&rig),
        [ChannelChange::UpdateEmail(EmailSenders::Domains(vec![
            "example.test".into(),
            "another.example".into()
        ]))]
    );
    assert!(!dialog_open(&shell, cx));
}

#[test]
fn saved_domains_are_shown_and_saved_again_without_retyping() {
    let rig = Rig::start();
    rig.core.channel_data.lock().unwrap().insert(
        format!("email:{CHANNEL}"),
        ChannelData(serde_json::json!({
            "emailAddressDetails":{"emailId":"synthetic@example.invalid"},
            "allowedSenders":{"allowedSenderType":"domains", "allowedDomains":["example.test", "other.example"]}
        })),
    );
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    click(cx, "channel-email-settings");
    click(cx, "channel-management-save");
    assert_eq!(
        email_writes(&rig),
        [ChannelChange::UpdateEmail(EmailSenders::Domains(vec![
            "example.test".into(),
            "other.example".into()
        ]))]
    );
}

/// The installed app showed "Couldn't load the channel settings" for a channel with no address; browser Teams gives
/// it one as the dialog opens (capture 2026-12-01).
#[test]
fn a_channel_without_an_address_gets_one_at_once_and_shows_no_error() {
    let rig = Rig::start();
    rig.core
        .channel_data
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"), ChannelData(serde_json::json!({})));
    *rig.core.hold_team_writes.lock().unwrap() = true;
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    assert_eq!(email_writes(&rig), [ChannelChange::CreateEmail]);
    assert!(bounds(cx, "channel-email-loading").is_some());
    rig.core
        .channel_data
        .lock()
        .unwrap()
        .remove(&format!("email:{CHANNEL}"));
    rig.core
        .held_team_writes
        .lock()
        .unwrap()
        .remove(0)
        .send(Ok(teams_core::TeamWritten::default()));
    assert!(bounds(cx, "channel-email-address").is_some());
    assert!(bounds(cx, "channel-email-failed").is_none());
    assert!(bounds(cx, "channel-management-error").is_none());
    assert_eq!(email_writes(&rig).len(), 1);
}

#[test]
fn a_create_that_still_reads_no_address_fails_once_without_a_second_create() {
    let rig = Rig::start();
    rig.core
        .channel_data
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"), ChannelData(serde_json::json!({})));
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-failed").is_some());
    assert_eq!(email_writes(&rig), [ChannelChange::CreateEmail]);
    click(cx, "channel-management-reload");
    assert!(bounds(cx, "channel-email-failed").is_some());
    assert_eq!(email_writes(&rig), [ChannelChange::CreateEmail], "Try again only reads");
}

#[test]
fn try_again_after_a_refused_create_creates_again() {
    let rig = Rig::start();
    rig.core
        .channel_data
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"), ChannelData(serde_json::json!({})));
    let (shell, cx) = shell(&rig);
    *rig.core.team_written.lock().unwrap() = None;
    *rig.core.team_refusal.lock().unwrap() = Some("MadeUpRefusal".to_owned());
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-failed").is_some());
    *rig.core.team_written.lock().unwrap() = Some(teams_core::TeamWritten::default());
    click(cx, "channel-management-reload");
    assert_eq!(
        email_writes(&rig),
        [ChannelChange::CreateEmail, ChannelChange::CreateEmail]
    );
    click(cx, "channel-management-reload");
    assert_eq!(email_writes(&rig).len(), 2, "a create that worked is not sent again");
}

#[test]
fn try_again_after_a_create_with_an_unknown_outcome_only_reads() {
    let rig = Rig::start();
    rig.core
        .channel_data
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"), ChannelData(serde_json::json!({})));
    let (shell, cx) = shell(&rig);
    *rig.core.team_written.lock().unwrap() = None;
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-failed").is_some());
    *rig.core.team_written.lock().unwrap() = Some(teams_core::TeamWritten::default());
    click(cx, "channel-management-reload");
    assert_eq!(email_writes(&rig), [ChannelChange::CreateEmail], "no blind resend");
    assert!(bounds(cx, "channel-email-failed").is_some());
}

#[test]
fn remove_asks_first_and_back_keeps_the_address() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    click(cx, "channel-email-remove");
    assert!(bounds(cx, "channel-email-confirm").is_some());
    assert!(email_writes(&rig).is_empty(), "the question sends nothing");
    click(cx, "channel-email-remove-back");
    assert!(bounds(cx, "channel-email-address").is_some());
    click(cx, "channel-email-remove");
    cx.simulate_keystrokes("escape");
    assert!(bounds(cx, "channel-email-address").is_some(), "Escape is Back");
    assert!(email_writes(&rig).is_empty());
    click(cx, "channel-email-remove");
    click(cx, "channel-email-remove-confirm");
    assert_eq!(email_writes(&rig), [ChannelChange::RemoveEmail]);
    assert!(!dialog_open(&shell, cx));
}

#[test]
fn a_failed_read_shows_the_teams_error_and_try_again_reads_again() {
    let rig = Rig::start();
    rig.core
        .channel_data_errors
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"));
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-failed").is_some());
    assert!(email_writes(&rig).is_empty(), "a failed read never creates");
    rig.core.channel_data_errors.lock().unwrap().clear();
    click(cx, "channel-management-reload");
    assert!(bounds(cx, "channel-email-address").is_some());
    assert!(email_writes(&rig).is_empty());
}

#[test]
fn a_refused_read_says_the_account_has_no_access_and_never_creates() {
    let rig = Rig::start();
    rig.core
        .channel_data_errors
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"));
    *rig.core.team_refusal.lock().unwrap() = Some("Forbidden".to_owned());
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-failed-forbidden").is_some());
    assert!(bounds(cx, "channel-email-failed-load").is_none());
    assert!(email_writes(&rig).is_empty());
}

#[test]
fn a_failed_read_without_a_code_is_a_load_failure() {
    let rig = Rig::start();
    rig.core
        .channel_data_errors
        .lock()
        .unwrap()
        .insert(format!("email:{CHANNEL}"));
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    assert!(bounds(cx, "channel-email-failed-load").is_some());
    assert!(bounds(cx, "channel-email-failed-forbidden").is_none());
}

/// Presses each key down and up after a draw, as a person does: a focused button clicks on the key's release.
fn press(cx: &mut VisualTestContext, keys: &'static str) {
    for spec in keys.split(' ') {
        let keystroke = Keystroke::parse(spec).unwrap();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }
}

fn chosen_senders(cx: &mut VisualTestContext) -> Vec<&'static str> {
    ["anyone", "members", "domains"]
        .into_iter()
        .filter(|key| bounds(cx, &format!("channel-email-allowed-{key}-dot")).is_some())
        .collect()
}

#[test]
fn the_keyboard_reaches_the_sender_choices_as_a_radio_group() {
    let rig = Rig::start();
    let (shell, cx) = keyboard_shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    // Tab: Remove, Tab: Advanced settings, which Enter opens
    press(cx, "tab tab enter");
    assert_eq!(chosen_senders(cx), ["members"]);
    // Tab: the chosen row, whose arrows choose the others
    press(cx, "tab down");
    assert_eq!(chosen_senders(cx), ["domains"], "Tab reached the chosen row");
    press(cx, "down");
    assert_eq!(chosen_senders(cx), ["anyone"], "Down wraps round");
    press(cx, "down");
    assert_eq!(chosen_senders(cx), ["members"], "the keyboard follows the choice");
    press(cx, "end");
    assert_eq!(chosen_senders(cx), ["domains"]);
    // Tab: out of the group, where the arrows choose nothing
    press(cx, "tab down");
    assert_eq!(chosen_senders(cx), ["domains"], "one Tab left the group");
    assert!(email_writes(&rig).is_empty(), "choosing sends nothing");
}

#[test]
fn an_unknown_sender_type_keeps_the_first_choice_a_tab_stop() {
    let rig = Rig::start();
    rig.core.channel_data.lock().unwrap().insert(
        format!("email:{CHANNEL}"),
        ChannelData(serde_json::json!({
            "emailAddressDetails":{"emailId":"synthetic-channel@example.invalid"},
            "allowedSenders":{"allowedSenderType":"synthetic-unknown","allowedDomains":[]}
        })),
    );
    let (shell, cx) = keyboard_shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    press(cx, "tab tab enter");
    assert!(chosen_senders(cx).is_empty());
    press(cx, "tab down");
    assert_eq!(chosen_senders(cx), ["members"], "Tab reached the first row");
}

#[test]
fn a_failed_remove_keeps_the_dialog_with_a_problem() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    *rig.core.team_written.lock().unwrap() = None;
    open(&shell, ChannelChoice::Email, cx);
    click(cx, "channel-email-remove");
    click(cx, "channel-email-remove-confirm");
    assert!(dialog_open(&shell, cx));
    assert!(bounds(cx, "channel-email-address").is_some());
    assert!(bounds(cx, "channel-management-error").is_some());
    assert_eq!(email_writes(&rig), [ChannelChange::RemoveEmail]);
}

/// Teams shows the whole `<channel> - <team> <address>` line; a cut line hid the address end.
#[test]
fn a_long_address_line_shows_whole_in_a_dialog_as_wide_as_teams() {
    let rig = Rig::start();
    let address = "0a1b2c3d4e5f.synthetic-tenant-with-a-long-name.example.invalid@teams.example.invalid";
    rig.core.channel_data.lock().unwrap().insert(
        format!("email:{CHANNEL}"),
        ChannelData(serde_json::json!({
            "emailAddressDetails":{"emailId":address},
            "allowedSenders":{"allowedSenderType":"members"}
        })),
    );
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    let dialog = bounds(cx, "channel-management-dialog").expect("dialog drawn");
    assert_eq!(dialog.size.width, gpui::px(600.0), "the web dialog's width");
    let line = bounds(cx, "channel-email-line").expect("line drawn");
    let address_box = bounds(cx, "channel-email-address").expect("box drawn");
    assert!(
        line.size.height > gpui::px(30.0),
        "a line too long for one row wraps: {line:?}"
    );
    assert!(
        address_box.size.height >= line.size.height,
        "the box grows with the line"
    );
    click(cx, "channel-email-copy");
    assert_eq!(
        rig.cx.read(|cx| cx.read_from_clipboard().unwrap().text().unwrap()),
        format!("Synthetic channel - Synthetic team <{address}>")
    );
}

/// Teams aligns the actions left with their icons at the edge, and marks the chosen sender with a dot.
#[test]
fn email_actions_align_left_and_the_chosen_sender_has_a_radio_dot() {
    let rig = Rig::start();
    let (shell, cx) = shell(&rig);
    open(&shell, ChannelChoice::Email, cx);
    click(cx, "channel-email-settings");
    let address_box = bounds(cx, "channel-email-address").expect("box drawn");
    for action in ["channel-email-remove", "channel-email-settings"] {
        let row = bounds(cx, action).expect("action drawn");
        assert_eq!(row.origin.x, address_box.origin.x, "{action} starts at the left edge");
        assert!(
            row.size.width < address_box.size.width / 2.0,
            "{action} is not stretched"
        );
    }
    assert!(
        bounds(cx, "channel-email-allowed-members-dot").is_some(),
        "members is chosen"
    );
    assert!(bounds(cx, "channel-email-allowed-anyone-dot").is_none());
    click(cx, "channel-email-allowed-anyone");
    assert!(bounds(cx, "channel-email-allowed-anyone-dot").is_some());
    assert!(bounds(cx, "channel-email-allowed-members-dot").is_none());
}
