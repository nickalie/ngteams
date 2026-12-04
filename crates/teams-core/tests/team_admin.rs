//! The team pages through the engine, on the mock (`teams_core::team_admin`, `teams_core::team_apps`): each read goes
//! where the web client's page sends it and comes back as the page shows it, a failed one as nothing; a write managing
//! a team goes through the outbox, its answer read and Teams' refusal told by its code; the account's own view of a
//! team changes the stored teams at once.
//!
//! Every id, name and token here is the mock's made-up one.

#![cfg(test)]

use std::future::{self, Future};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use teams_auth::secrets::Secret;
use teams_auth::token::TokenError;
use teams_core::engine::{self, EngineHandle, EngineOptions, Event, Parts};
use teams_core::{EngineError, Outbox, TeamChange};
use teams_mock::{
    AMS_BASE, CHAT_BASE, CSA_BASE, ChatServiceMock, LAB_A, LAB_B, LAB_C, MIDDLE_TIER_BASE, PROVISIONING_BASE,
    USER_PROFILE_BASE,
};
use teams_proto::Mri;
use teams_proto::{
    AnalyticsPeriod, Author, Client, Credentials, HttpTransport, MemberUpdate, NewTeam, OwnTeamView, PastedFormat,
    TeamPicture, TeamRole, TeamWrite,
};
use teams_store::Store;

/// The mock's one team, as its CSA answer lists it.
const TEAM: &str = "19:channel0001@thread.tacv2";
const GROUP: &str = "00000000-0000-4000-8000-0000000000aa";
const MT_PATH: &str = "/api/mt/part/amer-03";

const WAIT: Duration = Duration::from_secs(20);

/// One account's mock token, for every audience.
struct Tokens(String);

impl Credentials for Tokens {
    fn bearer(&self, _audience: &str) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }

    fn bearer_rejected(&self, _audience: &str, _: &Secret) -> impl Future<Output = Result<Secret, TokenError>> + Send {
        future::ready(Ok(Secret::new(self.0.clone())))
    }
}

struct Rig {
    mock: ChatServiceMock,
    handle: EngineHandle,
    _dir: tempfile::TempDir,
}

async fn setup() -> Rig {
    let mock = ChatServiceMock::start().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let tokens = Arc::new(Tokens(mock.token(LAB_A).unwrap()));
    let origin = mock.origin();
    let http = || {
        HttpTransport::with_mock_origin(Arc::clone(&tokens), CHAT_BASE, &origin)
            .unwrap()
            .for_account(Mri::new(LAB_A))
            .with_middle_tier(MIDDLE_TIER_BASE)
            .unwrap()
            .with_provisioning(PROVISIONING_BASE)
            .unwrap()
            .with_ams(AMS_BASE)
            .unwrap()
    };
    let transport = Arc::new(http().with_csa(CSA_BASE).unwrap());
    let reads = http()
        .with_csa(CSA_BASE)
        .unwrap()
        .with_user_profile(USER_PROFILE_BASE)
        .unwrap();
    let outbox = Outbox::new(transport, Author::new(Mri::new(LAB_A), "Lab account"));
    let handle = engine::start(Parts {
        calls: None,
        store: Store::open(&dir.path().join("store").join("a.sqlite")).unwrap(),
        client: Arc::new(Client::new(reads)),
        outbox,
        push: None,
        options: EngineOptions {
            tick: Duration::from_millis(50),
            catch_up_retry: Duration::from_millis(500),
            ..EngineOptions::default()
        },
        known_names: Vec::new(),
    })
    .unwrap();
    Rig {
        mock,
        handle,
        _dir: dir,
    }
}

impl Rig {
    /// The teams once a read settled them.
    async fn settled(&mut self) {
        let _ = self.handle.requests().teams().await.unwrap();
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let event = tokio::time::timeout_at(deadline, self.handle.next_event())
                .await
                .expect("no read of the teams in time")
                .expect("the engine stopped");
            if matches!(event, Event::Teams) {
                return;
            }
        }
    }

    /// The paths (below the origin) and query of every request the mock took so far that `pick` keeps.
    async fn sent(&self, pick: impl Fn(&str) -> bool) -> Vec<(String, String, String)> {
        self.mock
            .received_requests()
            .await
            .into_iter()
            .filter(|request| pick(request.url.path()))
            .map(|request| {
                (
                    request.method.to_string(),
                    request.url.path().to_owned(),
                    request.url.query().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    }

    async fn stored_team(&self) -> teams_store::Team {
        let teams = self.handle.requests().teams().await.unwrap().expect("teams read");
        teams.into_iter().find(|team| team.id == TEAM).expect("the mock's team")
    }
}

#[tokio::test]
async fn a_team_s_people_come_owners_first_named_bots_left_out() {
    let rig = setup().await;
    // the mock keeps no profiles: the lookup is answered here, c's left out
    rig.mock
        .answer_next(
            "POST",
            "fetchShortProfile",
            200,
            &json!({"type": "Microsoft.SkypeSpaces.MiddleTier.Models.IUserIdentity", "value": [
                {"mri": LAB_A, "displayName": "Lab A", "email": "lab-a@lab.example.com"},
                {"mri": LAB_B, "displayName": "Lab B", "userPrincipalName": "lab-b@lab.example.com",
                 "jobTitle": "Made-up title", "officeLocation": "Made-up office"},
            ]}),
        )
        .await;
    let roster = rig.handle.requests().team_roster(TEAM).await.unwrap();
    let mris: Vec<_> = roster.iter().map(|member| member.mri.as_str()).collect();
    assert_eq!(mris, [LAB_A, LAB_B, LAB_C]);
    assert!(roster[0].owner && !roster[1].owner && !roster[2].owner);
    let names: Vec<_> = roster.iter().map(|member| member.name.as_str()).collect();
    assert_eq!(names, ["Lab A", "Lab B", "Unknown user"]);
    assert_eq!(roster[0].email.as_deref(), Some("lab-a@lab.example.com"));
    assert_eq!(roster[1].email.as_deref(), Some("lab-b@lab.example.com"));
    assert_eq!(roster[1].title.as_deref(), Some("Made-up title"));
    assert_eq!(roster[1].location.as_deref(), Some("Made-up office"));
    assert_eq!(roster[2].email, None);
    assert!(roster.iter().all(|member| !member.guest));
    assert!(roster.iter().all(|member| !member.name.is_empty()));
    let reads = rig
        .sent(|path| path.ends_with(&format!("threads/{TEAM}/members")))
        .await;
    assert_eq!(reads.len(), 2);
    assert!(reads[0].2.contains("selectMemberRoles=Admin"), "{reads:?}");
    assert!(reads[1].2.contains("selectMemberRoles=User%7CGuest"), "{reads:?}");
}

#[tokio::test]
async fn a_team_s_settings_tags_code_and_channels_are_read_as_the_pages_show_them() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    rig.mock
        .answer_next(
            "GET",
            &format!("threads/{TEAM}"),
            200,
            &json!({"properties": {"spaceAdminSettings": "{\"made\":\"up\"}"}}),
        )
        .await;
    assert_eq!(
        requests.team_settings(TEAM).await.unwrap().as_deref(),
        Some("{\"made\":\"up\"}")
    );

    // the mock's CSA answers only the teams read, so the tags are answered here
    rig.mock
        .answer_next(
            "GET",
            "tagCards",
            200,
            &json!({
                "tagCards": [{"id": "tag-1", "tagName": "Release", "tagDescription": "Made up", "memberCount": 2,
                              "version": 3}],
                "teamTagSettings": {"onlyOwnersCanUpdate": false, "enableAutomaticTags": true},
            }),
        )
        .await;
    let tags = requests.team_tags(TEAM).await.unwrap();
    assert_eq!(tags.tags.len(), 1);
    assert_eq!((tags.tags[0].name.as_str(), tags.tags[0].version), ("Release", 3));
    assert!(!tags.owners_only && tags.automatic);

    assert_eq!(requests.team_code(TEAM).await.unwrap(), None, "no code yet: a 204");
    rig.mock
        .answer_next("GET", "joinCode", 200, &json!({"joinCode": "madeup1"}))
        .await;
    assert_eq!(requests.team_code(TEAM).await.unwrap().as_deref(), Some("madeup1"));

    let channels = requests.team_channels(GROUP).await.unwrap();
    let names: Vec<_> = channels.iter().map(|channel| channel.name.as_str()).collect();
    assert_eq!(names, ["General", "Made-up Channel"]);
    assert!(
        channels
            .iter()
            .all(|channel| !channel.archived && channel.kind == "Standard")
    );

    assert!(requests.pending_invites().await.unwrap().is_empty());
    rig.mock
        .answer_next(
            "GET",
            "users/me/invitations",
            200,
            &json!({"invitations": [{"id": "inv-1", "channelDisplayName": "Shared", "teamDisplayName": "Made-up",
                                      "invitedBy": "Lab B"}]}),
        )
        .await;
    let invites = requests.pending_invites().await.unwrap();
    assert_eq!(invites.len(), 1);
    assert_eq!((invites[0].id.as_str(), invites[0].from.as_str()), ("inv-1", "Lab B"));
}

#[tokio::test]
async fn a_read_the_service_refuses_comes_back_as_nothing() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    rig.mock.refuse_next("GET", "tagCards", 403).await;
    assert_eq!(
        requests.team_tags(TEAM).await.unwrap(),
        teams_proto::TagsRead::default()
    );
    rig.mock
        .refuse_next("GET", &format!("groups/{GROUP}/channels"), 403)
        .await;
    assert!(requests.team_channels(GROUP).await.unwrap().is_empty());
    rig.mock.refuse_next("GET", "users/me/invitations", 403).await;
    assert!(requests.pending_invites().await.unwrap().is_empty());
    rig.mock.refuse_next("GET", "summary-timeseries", 403).await;
    assert_eq!(
        requests
            .team_analytics(GROUP, AnalyticsPeriod::LastSevenDays)
            .await
            .unwrap(),
        None
    );
    rig.mock.refuse_next("GET", "summary-timeseries", 403).await;
    assert!(
        requests
            .all_teams_analytics(AnalyticsPeriod::LastSevenDays)
            .await
            .unwrap()
            .is_empty()
    );
    rig.mock.refuse_next("GET", "teams/suggested", 403).await;
    assert!(requests.joinable_teams(None).await.unwrap().is_empty());
    rig.mock.refuse_next("POST", "users/searchV2", 403).await;
    assert!(requests.addable_people("lab").await.unwrap().is_empty());
    rig.mock.refuse_next("POST", "findJoinRequests", 403).await;
    assert!(requests.team_join_requests(GROUP).await.unwrap().is_empty());
    rig.mock.refuse_next("POST", "aggregatedEntitlements", 403).await;
    assert!(requests.team_apps(TEAM).await.unwrap().is_empty());
    rig.mock.refuse_next("POST", "apps/store", 403).await;
    assert!(requests.app_store().await.unwrap().is_empty());
    rig.mock.refuse_next("GET", "en-us", 403).await;
    assert!(requests.team_templates().await.unwrap().is_empty());
    rig.mock.refuse_next("GET", &format!("threads/{TEAM}"), 403).await;
    assert_eq!(requests.team_settings(TEAM).await.unwrap(), None);
    rig.mock.refuse_next("GET", "joinCode", 403).await;
    assert_eq!(requests.team_code(TEAM).await.unwrap(), None);
    rig.mock.refuse_next("GET", "usergroups", 403).await;
    assert_eq!(requests.owned_groups().await.unwrap(), None);
    rig.mock.refuse_next("GET", "Public/en-US", 403).await;
    assert_eq!(requests.team_template("made.up.template.project").await.unwrap(), None);
}

#[tokio::test]
async fn analytics_of_a_team_a_channel_and_all_teams_are_read_for_the_period() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let team = requests
        .team_analytics(GROUP, AnalyticsPeriod::LastThirtyDays)
        .await
        .unwrap()
        .expect("a team's analytics");
    assert_eq!(team.active_users, 5);
    assert_eq!(team.active_users_by_day.len(), 7);
    assert_eq!((team.posts, team.replies, team.mentions), (12, 20, 7));
    let all = requests
        .all_teams_analytics(AnalyticsPeriod::LastNinetyDays)
        .await
        .unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "Made-up Team");
    let channel = requests
        .channel_analytics(GROUP, TEAM, AnalyticsPeriod::LastSevenDays)
        .await
        .unwrap()
        .expect("a channel's analytics");
    assert_eq!(channel.meetings, 1);
    let sent = rig.sent(|path| path.ends_with("summary-timeseries")).await;
    let periods: Vec<_> = sent
        .iter()
        .map(|(_, _, query)| {
            query
                .split('&')
                .find(|pair| pair.starts_with("timeperiod="))
                .unwrap_or("")
        })
        .collect();
    assert_eq!(
        periods,
        [
            "timeperiod=last-thirty-days",
            "timeperiod=last-ninety-days",
            "timeperiod=last-seven-days"
        ]
    );
    assert!(sent[2].1.contains(&format!("/channels/{TEAM}/")), "{sent:?}");
}

#[tokio::test]
async fn the_teams_to_join_and_the_people_to_add_are_found() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let suggested = requests.joinable_teams(None).await.unwrap();
    let names: Vec<_> = suggested.iter().map(|team| team.name.as_str()).collect();
    assert_eq!(names, ["Made-up Public Team", "Second Made-up Team"]);
    rig.mock
        .answer_next(
            "GET",
            "teams/find",
            200,
            &json!({"value": [{"id": "00000000-0000-4000-8000-0000000000ad", "displayName": "Found",
                               "accessType": "Private"}]}),
        )
        .await;
    let found = requests.joinable_teams(Some("found".to_owned())).await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(!found[0].public);
    let sent = rig.sent(|path| path.ends_with("teams/find")).await;
    assert!(sent[0].2.contains("keywords=found"), "{sent:?}");

    let people = requests.addable_people("lab").await.unwrap();
    let mris: Vec<_> = people.iter().map(|person| person.mri.as_str()).collect();
    assert_eq!(mris, [LAB_B, LAB_C]);
}

#[tokio::test]
async fn the_people_asking_to_join_are_named() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    assert!(requests.team_join_requests(GROUP).await.unwrap().is_empty());
    rig.mock
        .answer_next(
            "POST",
            "findJoinRequests",
            200,
            &json!({"joinRequestsPerTeam": {GROUP: [{"userMri": LAB_B}, {"UserMri": LAB_C}, {"other": 1}]}}),
        )
        .await;
    let asking = requests.team_join_requests(GROUP).await.unwrap();
    let mris: Vec<_> = asking.iter().map(|member| member.mri.as_str()).collect();
    assert_eq!(mris, [LAB_B, LAB_C]);
    let names: Vec<_> = asking.iter().map(|member| member.name.as_str()).collect();
    assert_eq!(names, ["Lab B", "Lab C"]);
    assert!(asking.iter().all(|member| !member.owner && !member.guest));

    // someone whose profile isn't read is still listed, unnamed
    let outsider = "8:orgid:00000000-0000-4000-8000-0000000000fe";
    rig.mock
        .answer_next(
            "POST",
            "findJoinRequests",
            200,
            &json!({"joinRequestsPerTeam": {GROUP: [{"userMri": outsider}]}}),
        )
        .await;
    let asking = requests.team_join_requests(GROUP).await.unwrap();
    assert_eq!(asking.len(), 1);
    assert_eq!(asking[0].mri, outsider);
    assert_eq!(asking[0].name, "Unknown user");
    assert_eq!(asking[0].email, None);
}

#[tokio::test]
async fn a_team_s_picture_is_read_when_it_is_a_picture() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let picture = TeamPicture {
        own: "00000000-0000-4000-8000-0000000000a1".to_owned(),
        group: GROUP.to_owned(),
        name: "Made-up".to_owned(),
        etag: "e".to_owned(),
    };
    assert!(
        requests.team_picture(picture.clone()).await.unwrap().is_none(),
        "nothing served"
    );
    rig.mock
        .answer_next(
            "GET",
            &format!("profilepicturev2/teams/{GROUP}"),
            200,
            &json!("not a picture"),
        )
        .await;
    assert!(
        requests.team_picture(picture.clone()).await.unwrap().is_none(),
        "bytes of no picture's format"
    );
    let path = format!("{MT_PATH}/beta/users/{}/profilepicturev2/teams/{GROUP}", picture.own);
    rig.mock
        .serve_bytes(&path, "image/png", b"\x89PNG made up".to_vec())
        .await;
    let read = requests
        .team_picture(picture.clone())
        .await
        .unwrap()
        .expect("a picture");
    assert_eq!(read.format, PastedFormat::Png);
    assert_eq!(read.bytes, b"\x89PNG made up");

    assert_eq!(requests.default_team_picture("Made-up").await.unwrap(), None);
    rig.mock
        .serve_bytes(
            &format!("{MT_PATH}/beta/teams/defaultProfilePicture"),
            "image/png",
            b"\x89PNG default".to_vec(),
        )
        .await;
    assert_eq!(
        requests.default_team_picture("Made-up").await.unwrap().as_deref(),
        Some(&b"\x89PNG default"[..])
    );
}

#[tokio::test]
async fn a_team_s_apps_the_store_and_templates_are_read() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let apps = requests.team_apps(TEAM).await.unwrap();
    assert_eq!(apps.len(), 2, "the app Teams keeps for itself isn't listed");
    let store = requests.app_store().await.unwrap();
    assert_eq!(store.len(), 4);
    let templates = requests.team_templates().await.unwrap();
    assert!(!templates.is_empty());
    let template = requests.team_template(templates[0].id.clone()).await.unwrap();
    assert!(template.is_some());
    assert_eq!(requests.owned_groups().await.unwrap(), Some(0));
}

const HELPER: &str = "00000000-0000-4000-8000-00000000a004";
const POLLS: &str = "00000000-0000-4000-8000-00000000a005";
const PRE_CONSENTED: &str = teams_mock::PRE_CONSENTED;
const CHAT: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";

#[tokio::test]
async fn the_apps_page_reads_the_store_s_sections_and_what_was_added() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let listing = requests.app_listing().await.unwrap();
    assert_eq!(listing.sections.org, [HELPER]);
    assert_eq!(listing.sections.popular.len(), 2);
    assert_eq!(
        listing.sections.ratings.get(HELPER).map(|rating| rating.tenths),
        Some(43)
    );
    let helper = listing.app(HELPER).expect("the org's app is defined");
    assert_eq!(helper.app.name, "Made-up Helper");
    assert!(helper.definition.places().personal);
    assert!(listing.app("not listed").is_none());
    assert_eq!(app_ids(&requests.user_apps().await.unwrap()), [PRE_CONSENTED]);
    assert!(requests.chat_apps(CHAT).await.unwrap().is_empty());
    rig.mock.refuse_next("POST", "apps/store", 403).await;
    assert_eq!(requests.app_listing().await.unwrap(), teams_core::AppListing::default());
}

#[tokio::test]
async fn an_app_is_added_for_oneself_to_a_chat_and_to_a_team_and_removed_again() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let listing = requests.app_listing().await.unwrap();
    let definition = |id: &str| listing.app(id).expect("defined").definition.clone();
    let write = |write: TeamWrite| requests.team_write(write, None);

    write(TeamWrite::AddPersonalApp {
        app: definition(HELPER),
    })
    .await
    .unwrap();
    let mine = requests.user_apps().await.unwrap();
    assert_eq!(app_ids(&mine), [PRE_CONSENTED, HELPER], "by name");
    write(TeamWrite::AddChatApp {
        chat: CHAT.to_owned(),
        app: definition(POLLS),
    })
    .await
    .unwrap();
    let in_chat = requests.chat_apps(CHAT).await.unwrap();
    assert_eq!(
        in_chat.iter().map(|app| app.app.name.as_str()).collect::<Vec<_>>(),
        ["Made-up Polls"]
    );
    write(TeamWrite::AddApp {
        team: TEAM.to_owned(),
        app: definition(POLLS),
    })
    .await
    .unwrap();
    assert_eq!(
        rig.mock.apps_added(&teams_mock::AppPlace::Team(TEAM.to_owned())),
        [POLLS]
    );
    assert!(
        team_app_ids(&rig).await.contains(&POLLS.to_owned()),
        "the team lists it at once"
    );

    write(TeamWrite::RemovePersonalApp { app: HELPER.to_owned() })
        .await
        .unwrap();
    write(TeamWrite::RemoveChatApp {
        chat: CHAT.to_owned(),
        app: POLLS.to_owned(),
    })
    .await
    .unwrap();
    write(TeamWrite::RemoveApp {
        team: TEAM.to_owned(),
        app: POLLS.to_owned(),
    })
    .await
    .unwrap();
    assert_eq!(app_ids(&requests.user_apps().await.unwrap()), [PRE_CONSENTED]);
    assert!(requests.chat_apps(CHAT).await.unwrap().is_empty());
    assert!(!team_app_ids(&rig).await.contains(&POLLS.to_owned()));
    assert!(
        rig.mock
            .apps_added(&teams_mock::AppPlace::Team(TEAM.to_owned()))
            .is_empty()
    );

    assert_eq!(
        entitlement_writes(&rig).await,
        [
            ("POST".to_owned(), "/beta/users/apps/entitlements".to_owned()),
            ("POST".to_owned(), format!("/beta/chats/{CHAT}/apps/entitlements")),
            ("POST".to_owned(), format!("/beta/teams/{TEAM}/apps/entitlements")),
            ("DELETE".to_owned(), format!("/beta/users/apps/entitlements/{HELPER}")),
            (
                "DELETE".to_owned(),
                format!("/beta/chats/{CHAT}/apps/entitlements/{POLLS}")
            ),
            (
                "DELETE".to_owned(),
                format!("/beta/teams/{TEAM}/apps/entitlements/{POLLS}")
            ),
        ]
    );
}

#[tokio::test]
async fn an_app_the_service_refuses_to_add_is_told_and_not_listed() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let listing = requests.app_listing().await.unwrap();
    let helper = listing.app(HELPER).expect("defined").definition.clone();
    rig.mock.refuse_next("POST", "users/apps/entitlements", 403).await;
    let refused = requests
        .team_write(TeamWrite::AddPersonalApp { app: helper }, None)
        .await;
    assert!(
        matches!(refused, Err(EngineError::TeamNotChanged { .. })),
        "{refused:?}"
    );
    assert_eq!(app_ids(&requests.user_apps().await.unwrap()), [PRE_CONSENTED]);
}

#[tokio::test]
async fn a_pre_consented_app_and_a_team_s_first_app_are_listed_and_removed() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let mine = requests.user_apps().await.unwrap();
    assert_eq!(app_ids(&mine), [PRE_CONSENTED], "as Teams lists Approvals");
    assert_eq!(mine[0].app.name, "Made-up Approvals");
    requests
        .team_write(
            TeamWrite::RemovePersonalApp {
                app: PRE_CONSENTED.to_owned(),
            },
            None,
        )
        .await
        .unwrap();
    assert!(requests.user_apps().await.unwrap().is_empty());

    let planner = requests.team_apps(TEAM).await.unwrap()[0].id.clone();
    requests
        .team_write(
            TeamWrite::RemoveApp {
                team: TEAM.to_owned(),
                app: planner.clone(),
            },
            None,
        )
        .await
        .unwrap();
    let left = requests.team_apps(TEAM).await.unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left.iter().all(|app| app.id != planner));
    let writes = rig.sent(|path| path.contains("/entitlements/")).await;
    let writes: Vec<String> = writes
        .into_iter()
        .map(|(method, path, _)| format!("{method} {}", path.replace(MT_PATH, "")))
        .collect();
    assert_eq!(
        writes,
        [
            format!("DELETE /beta/users/apps/entitlements/{PRE_CONSENTED}"),
            format!("DELETE /beta/teams/{TEAM}/apps/entitlements/{planner}"),
        ]
    );
}

/// The entitlement writes the mock took, as method and path under the middle tier.
async fn entitlement_writes(rig: &Rig) -> Vec<(String, String)> {
    rig.sent(|path| path.ends_with("/entitlements") || path.contains("/entitlements/"))
        .await
        .into_iter()
        .map(|(method, path, _)| (method, path.replace(MT_PATH, "")))
        .collect()
}

/// The ids of the apps the team's Apps tab lists, read now.
async fn team_app_ids(rig: &Rig) -> Vec<String> {
    let apps = rig.handle.requests().team_apps(TEAM).await.unwrap();
    apps.into_iter().map(|app| app.id).collect()
}

fn app_ids(apps: &[teams_proto::StoreApp]) -> Vec<&str> {
    apps.iter().map(|app| app.app.id.as_str()).collect()
}

const HELPER_BOT: &str = "28:00000000-0000-4000-8000-00000000b004";
const APPROVALS_BOT: &str = "28:00000000-0000-4000-8000-00000000b006";

#[tokio::test]
async fn a_bot_is_known_by_its_app_from_the_account_s_apps_and_the_definitions_read() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let id_of = |app: Option<teams_proto::StoreApp>| app.map(|app| app.app.id);

    // the account's apps (Teams' and pre-consented ones too) name the bot
    assert_eq!(
        id_of(requests.bot_app(APPROVALS_BOT).await.unwrap()),
        Some(PRE_CONSENTED.to_owned())
    );
    assert_eq!(
        id_of(
            requests
                .known_bot_app("00000000-0000-4000-8000-00000000B006")
                .await
                .unwrap()
        ),
        Some(PRE_CONSENTED.to_owned()),
        "a 1:1 chat's id names the bot bare, in any case"
    );
    // a person's id is never read as an app's
    let b = LAB_B.trim_start_matches("8:orgid:");
    assert!(requests.known_bot_app(b).await.unwrap().is_none());
    // a bot no read brought is read by its id as an app's, once a run
    assert!(requests.bot_app(HELPER_BOT).await.unwrap().is_none());
    assert!(requests.bot_app(HELPER_BOT).await.unwrap().is_none());
    let sent = rig.mock.received_requests().await;
    let posted = |path: &str, body: Option<&str>| {
        sent.iter()
            .filter(|request| request.url.path().ends_with(path))
            .filter(|request| body.is_none_or(|body| String::from_utf8_lossy(&request.body).contains(body)))
            .count()
    };
    assert_eq!(
        posted("users/apps/aggregatedEntitlements", None),
        1,
        "the account's apps once"
    );
    assert_eq!(posted("users/apps/batchedDefinitions", Some("b004")), 1);
    assert_eq!(posted("users/apps/batchedDefinitions", Some(b)), 0);
    // the store's apps bring its app: found from then on
    requests.app_listing().await.unwrap();
    assert_eq!(
        id_of(requests.bot_app(HELPER_BOT).await.unwrap()),
        Some(HELPER.to_owned())
    );
}

/// A read by the bot's id that failed is no miss: an ask that waited on it reads again; one answered is the last.
#[tokio::test]
async fn a_bot_s_read_by_its_id_that_failed_is_read_again() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    // the account's apps first, so the reads after are the bot's alone
    assert!(requests.bot_app(APPROVALS_BOT).await.unwrap().is_some());
    rig.mock
        .refuse_next_after("POST", "users/apps/batchedDefinitions", 500, Duration::from_millis(200))
        .await;
    let (first, second) = tokio::join!(requests.bot_app(HELPER_BOT), requests.bot_app(HELPER_BOT));
    assert!(first.unwrap().is_none() && second.unwrap().is_none());
    assert!(requests.bot_app(HELPER_BOT).await.unwrap().is_none());
    let sent = rig.mock.received_requests().await;
    let reads = sent
        .iter()
        .filter(|request| request.url.path().ends_with("users/apps/batchedDefinitions"))
        .filter(|request| String::from_utf8_lossy(&request.body).contains("b004"))
        .count();
    assert_eq!(reads, 2, "the refused read, then the one answered; none after");
}

/// Asks at once for one bot share one answered read by its id: the ask that waited takes its answer.
#[tokio::test]
async fn asks_at_once_for_a_bot_share_one_read_by_its_id() {
    const SAME_ID: &str = "00000000-0000-4000-8000-00000000c001";
    let rig = setup().await;
    let requests = rig.handle.requests();
    // the account's apps first, so the reads after are the bot's alone
    assert!(requests.bot_app(APPROVALS_BOT).await.unwrap().is_some());
    let definition = json!([{ "id": SAME_ID, "name": "Made-up Same", "developerName": "Made-up Maker",
                              "bots": [{ "id": SAME_ID, "scopes": ["personal"] }] }]);
    rig.mock
        .answer_next_after_with(
            "POST",
            "users/apps/batchedDefinitions",
            200,
            &definition,
            Duration::from_millis(200),
        )
        .await;
    let bot = format!("28:{SAME_ID}");
    let (first, second) = tokio::join!(requests.bot_app(bot.clone()), requests.bot_app(bot.to_uppercase()));
    for app in [first.unwrap(), second.unwrap()] {
        assert_eq!(app.map(|app| app.app.id).as_deref(), Some(SAME_ID));
    }
    let sent = rig.mock.received_requests().await;
    let reads = sent
        .iter()
        .filter(|request| request.url.path().ends_with("users/apps/batchedDefinitions"))
        .filter(|request| String::from_utf8_lossy(&request.body).contains("c001"))
        .count();
    assert_eq!(reads, 1, "one read for both asks");
}

#[tokio::test]
async fn the_bots_people_can_mention_are_those_of_the_chat_s_or_the_team_s_apps() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let listing = requests.app_listing().await.unwrap();
    let definition = |id: &str| listing.app(id).expect("defined").definition.clone();
    assert!(requests.mentionable_bots(CHAT, false).await.unwrap().is_empty());
    for app in [POLLS, HELPER] {
        requests
            .team_write(
                TeamWrite::AddChatApp {
                    chat: CHAT.to_owned(),
                    app: definition(app),
                },
                None,
            )
            .await
            .unwrap();
    }
    // Helper's bot is for 1:1 chats only
    assert_eq!(app_ids(&requests.mentionable_bots(CHAT, false).await.unwrap()), [POLLS]);
    // the team's Made-up Updates has a bot for teams; Made-up Planner none
    assert_eq!(
        app_ids(&requests.mentionable_bots(TEAM, true).await.unwrap()),
        ["00000000-0000-4000-8000-00000000a002"]
    );
    // what they read is known by its bots from then on, a failed read is nothing
    assert!(
        requests
            .known_bot_app("00000000-0000-4000-8000-00000000b002")
            .await
            .unwrap()
            .is_some()
    );
    rig.mock.refuse_next("GET", "chatentitlements", 500).await;
    assert!(requests.mentionable_bots(CHAT, false).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_team_write_is_sent_and_its_change_is_listed_at_once() {
    let mut rig = setup().await;
    rig.settled().await;
    let requests = rig.handle.requests();
    rig.mock.answer_next("PATCH", "", 200, &json!({})).await;
    let written = requests
        .team_write(
            TeamWrite::Edit {
                team: TEAM.to_owned(),
                name: Some("Renamed".to_owned()),
                description: "made-up words".to_owned(),
                public: None,
            },
            Some(TeamChange::Edited {
                team: TEAM.to_owned(),
                name: Some("Renamed".to_owned()),
                description: "made-up words".to_owned(),
                public: None,
            }),
        )
        .await
        .unwrap();
    assert_eq!(written, teams_core::TeamWritten::default());
    let team = rig.stored_team().await;
    assert_eq!(team.name, "Renamed");
    assert_eq!(team.about.description, "made-up words");
}

#[tokio::test]
async fn a_new_team_is_listed_with_the_thread_its_answer_names() {
    let mut rig = setup().await;
    rig.settled().await;
    let requests = rig.handle.requests();
    rig.mock
        .answer_next(
            "POST",
            "",
            200,
            &json!({"value": {"objectId": "19:madeup0009@thread.tacv2", "siteInfo": {"groupId": "made-up-group"}}}),
        )
        .await;
    let draft = teams_store::Team {
        id: "draft".to_owned(),
        name: "Brand new".to_owned(),
        ..teams_store::Team::default()
    };
    let written = requests
        .team_write(
            TeamWrite::Create(NewTeam {
                name: "Brand new".to_owned(),
                description: String::new(),
                first_channel: "General".to_owned(),
                public: false,
            }),
            Some(TeamChange::Created(draft)),
        )
        .await
        .unwrap();
    assert_eq!(
        written.created,
        Some((
            "19:madeup0009@thread.tacv2".to_owned(),
            Some("made-up-group".to_owned())
        ))
    );
    let teams = requests.teams().await.unwrap().expect("teams");
    let made = teams
        .iter()
        .find(|team| team.id == "19:madeup0009@thread.tacv2")
        .expect("listed at once");
    assert_eq!(made.group_id.as_deref(), Some("made-up-group"));
}

#[tokio::test]
async fn people_added_that_the_answer_leaves_out_are_told() {
    let rig = setup().await;
    rig.mock
        .answer_next("PUT", "", 200, &json!({"value": {"failedMembers": [LAB_C]}}))
        .await;
    rig.mock
        .answer_next("POST", "", 200, &json!({"value": {"failedMembers": [LAB_C]}}))
        .await;
    let written = rig
        .handle
        .requests()
        .team_write(
            TeamWrite::AddMembers {
                team: TEAM.to_owned(),
                group: GROUP.to_owned(),
                members: vec![(Mri::new(LAB_B), TeamRole::Member), (Mri::new(LAB_C), TeamRole::Owner)],
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(written.not_added, [LAB_C]);
}

#[tokio::test]
async fn teams_refusal_comes_back_with_its_code_and_nothing_changes() {
    let mut rig = setup().await;
    rig.settled().await;
    let requests = rig.handle.requests();
    for verb in ["PUT", "POST", "DELETE"] {
        rig.mock
            .answer_next(verb, "", 403, &json!({"errorCode": "MadeUpRefusal"}))
            .await;
    }
    let refused = requests
        .team_write(
            TeamWrite::UpdateMember {
                team: TEAM.to_owned(),
                group: GROUP.to_owned(),
                member: Mri::new(LAB_B),
                update: MemberUpdate::Removed,
            },
            None,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, EngineError::TeamNotChanged { code: Some(code) } if code == "MadeUpRefusal"),
        "{refused:?}"
    );
    assert_eq!(refused.kind(), "team not changed");
}

#[tokio::test]
async fn hiding_a_team_for_the_account_reaches_nobody_and_lists_it_hidden() {
    let mut rig = setup().await;
    rig.settled().await;
    let requests = rig.handle.requests();
    rig.mock
        .answer_next(
            "GET",
            "/v1.0/me",
            200,
            &json!({"id": LAB_A.strip_prefix("8:orgid:").unwrap()}),
        )
        .await;
    rig.mock.answer_next("PUT", "hide", 200, &json!({})).await;
    requests
        .own_team_view(
            vec![OwnTeamView::HideAll { team: TEAM.to_owned() }],
            Some(TeamChange::Hidden {
                team: TEAM.to_owned(),
                hidden: true,
            }),
        )
        .await
        .unwrap();
    let team = rig.stored_team().await;
    assert!(team.about.hidden);
    assert!(team.channels.iter().all(|channel| !channel.shown));
    let sent = rig.sent(|path| path.ends_with(&format!("team/{TEAM}/hide"))).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "PUT");

    // a refused one changes nothing
    rig.mock
        .answer_next(
            "GET",
            "/v1.0/me",
            200,
            &json!({"id": LAB_A.strip_prefix("8:orgid:").unwrap()}),
        )
        .await;
    rig.mock.refuse_next("PUT", "conversations/show", 403).await;
    let refused = requests
        .own_team_view(
            vec![OwnTeamView::ShowAll { team: TEAM.to_owned() }],
            Some(TeamChange::Hidden {
                team: TEAM.to_owned(),
                hidden: false,
            }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(refused, EngineError::TeamNotChanged { code: None }),
        "{refused:?}"
    );
    assert!(rig.stored_team().await.about.hidden);
    let show = rig.sent(|path| path.ends_with("conversations/show")).await;
    assert_eq!(show.len(), 1, "the actor was verified and the service refused the show");
    assert_eq!(show[0].0, "PUT");
}

#[tokio::test]
async fn a_team_write_turned_away_for_its_token_goes_once_more() {
    let rig = setup().await;
    rig.mock.answer_next("PATCH", "", 401, &json!({})).await;
    rig.mock.answer_next("PATCH", "", 200, &json!({})).await;
    rig.handle
        .requests()
        .team_write(
            TeamWrite::Edit {
                team: TEAM.to_owned(),
                name: None,
                description: "made-up words".to_owned(),
                public: None,
            },
            None,
        )
        .await
        .unwrap();
    let sent = rig.sent(|path| path.ends_with(&format!("beta/teams/{TEAM}"))).await;
    let patches = sent.iter().filter(|(verb, _, _)| verb == "PATCH").count();
    assert_eq!(patches, 2, "{sent:?}");
}

#[tokio::test]
async fn people_a_channel_can_t_be_given_come_back_as_not_added() {
    let requests_of = |rig: &Rig| rig.handle.requests();
    // a channel's group in no form the service takes: nothing sent, nobody added
    let rig = setup().await;
    let not_added = requests_of(&rig)
        .add_channel_members(GROUP, "not-a-channel-group", vec![LAB_B.to_owned()])
        .await
        .unwrap();
    assert_eq!(not_added, [LAB_B]);
    // a people search the service refuses finds nobody
    rig.mock.refuse_next("POST", "users/profilesearch", 403).await;
    assert!(requests_of(&rig).team_people(TEAM, "lab").await.unwrap().is_empty());
    // An explicit service rejection reports everyone as not added and is not retried.
    let refused = setup().await;
    refused.mock.refuse_next("POST", "/users", 403).await;
    let not_added = requests_of(&refused)
        .add_channel_members(
            GROUP,
            "OID:00000000-0000-4000-8000-0000000000cc@00000000-0000-4000-8000-0000000000d0",
            vec![LAB_B.to_owned()],
        )
        .await
        .unwrap();
    assert_eq!(not_added, [LAB_B]);
    assert_eq!(
        refused
            .mock
            .received_requests()
            .await
            .iter()
            .filter(|request| request.url.path().ends_with("/users"))
            .count(),
        1,
        "one rejected attempt"
    );
}

const MANAGED: &str = "19:channel0002@thread.tacv2";
fn management_context() -> serde_json::Value {
    json!({"metadata":{"isPartialData":false},"teams":[{
        "id":TEAM,"displayName":"Synthetic team","memberRoleString":"admin",
        "teamSiteInformation":{"groupId":GROUP},"tenantId":"00000000-0000-4000-8000-0000000000d0",
        "channels":[{"id":MANAGED,"displayName":"Current","description":"Before","channelType":0,"isGeneral":false}]
    }]})
}
fn management(action: teams_proto::ChannelChange) -> TeamWrite {
    TeamWrite::Channel(teams_proto::ChannelWrite {
        target: teams_proto::ChannelTarget {
            team: TEAM.into(),
            team_group: GROUP.into(),
            channel: MANAGED.into(),
            channel_group: None,
            mailbox: None,
        },
        action,
    })
}
async fn fresh_context(rig: &Rig, body: &serde_json::Value) {
    rig.mock.answer_next("GET", "api/v3/teams/users/me", 200, body).await;
}
#[tokio::test]
async fn fresh_channel_edit_updates_only_the_selected_stored_channel() {
    let mut rig = setup().await;
    rig.settled().await;
    fresh_context(&rig, &management_context()).await;
    rig.mock
        .answer_next("PATCH", &format!("/channels/{MANAGED}"), 200, &json!({}))
        .await;
    rig.handle
        .requests()
        .team_write(
            management(teams_proto::ChannelChange::Edit {
                name: "Renamed".into(),
                description: "New description".into(),
            }),
            Some(TeamChange::ChannelEdited {
                team: TEAM.into(),
                channel: MANAGED.into(),
                name: "Renamed".into(),
                description: "New description".into(),
            }),
        )
        .await
        .unwrap();
    let team = rig.stored_team().await;
    let row = team.channels.iter().find(|row| row.id == MANAGED).unwrap();
    assert_eq!((&*row.name, &*row.about.description), ("Renamed", "New description"));
    assert_eq!(team.channels.iter().find(|row| row.general).unwrap().name, "General");
    let sent = rig.sent(|path| path.ends_with(&format!("/channels/{MANAGED}"))).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "PATCH");
}
#[tokio::test]
async fn fresh_channel_context_rejects_stale_group_role_type_and_missing_channel() {
    for fault in ["group", "role", "private", "missing", "archived", "partial"] {
        let mut rig = setup().await;
        rig.settled().await;
        let mut body = management_context();
        match fault {
            "group" => body["teams"][0]["teamSiteInformation"]["groupId"] = json!("changed"),
            "role" => body["teams"][0]["memberRoleString"] = json!("user"),
            "private" => body["teams"][0]["channels"][0]["channelType"] = json!(1),
            "missing" => body["teams"][0]["channels"] = json!([]),
            "archived" => body["teams"][0]["isArchived"] = json!(true),
            "partial" => body = json!({"metadata":{"isPartialData":true},"teams":[]}),
            _ => unreachable!(),
        }
        fresh_context(&rig, &body).await;
        let failed = rig
            .handle
            .requests()
            .team_write(
                management(teams_proto::ChannelChange::Edit {
                    name: "After".into(),
                    description: "After".into(),
                }),
                None,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(failed, EngineError::TeamNotChanged { .. }),
            "{fault}: {failed:?}"
        );
        let writes = rig.sent(|path| path.ends_with(&format!("/channels/{MANAGED}"))).await;
        assert!(writes.is_empty(), "{fault}: {writes:?}");
    }
}
#[tokio::test]
async fn reconciled_archive_and_delete_do_not_repeat_the_remote_mutation() {
    for gone in [false, true] {
        let mut rig = setup().await;
        rig.settled().await;
        let mut body = management_context();
        let (action, change) = if gone {
            body["teams"][0]["channels"] = json!([]);
            (
                teams_proto::ChannelChange::Delete,
                TeamChange::ChannelGone {
                    team: TEAM.into(),
                    channel: MANAGED.into(),
                },
            )
        } else {
            body["teams"][0]["channels"][0]["isArchived"] = json!(true);
            (
                teams_proto::ChannelChange::Archive {
                    archived: true,
                    site_read_only: false,
                },
                TeamChange::ChannelArchived {
                    team: TEAM.into(),
                    channel: MANAGED.into(),
                    archived: true,
                },
            )
        };
        fresh_context(&rig, &body).await;
        rig.handle
            .requests()
            .team_write(management(action), Some(change))
            .await
            .unwrap();
        let team = rig.stored_team().await;
        let channel = team.channels.iter().find(|row| row.id == MANAGED);
        if gone {
            assert!(channel.is_none());
        } else {
            assert!(channel.unwrap().about.archived);
        }
        let writes: Vec<_> = rig
            .mock
            .received_requests()
            .await
            .into_iter()
            .filter(|r| r.method.as_str() != "GET")
            .collect();
        assert!(writes.is_empty(), "{writes:?}");
    }
}
#[tokio::test]
async fn channel_membership_partial_success_is_reported_without_replay() {
    for body in [
        json!({"multipleStatus":[{"id":LAB_B}]}),
        json!({"failedMembers":[LAB_B]}),
        json!({"updatedMembersError":[LAB_B]}),
        json!({"results":[{"status":"Failed"}]}),
    ] {
        let mut rig = setup().await;
        rig.settled().await;
        fresh_context(&rig, &management_context()).await;
        rig.mock
            .answer_next("PUT", &format!("/channels/{MANAGED}/members"), 200, &body)
            .await;
        let failed = rig
            .handle
            .requests()
            .team_write(
                management(teams_proto::ChannelChange::Moderator {
                    mri: LAB_B.into(),
                    moderator: true,
                }),
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(failed,EngineError::TeamNotChanged{code:Some(code)} if code=="MemberChangeRejected"));
        assert_eq!(
            rig.sent(|path| path.ends_with(&format!("/channels/{MANAGED}/members")))
                .await
                .len(),
            1
        );
    }
}
fn hierarchy() -> serde_json::Value {
    json!({"isPartialResponse":false,"folderHierarchyVersion":42,"conversationFolderOrder":["favorites"],"conversationFolders":[{"id":"favorites","name":"Favorites","folderType":"Favorites","conversationFolderItems":[{"conversationId":MANAGED}]}]})
}
#[tokio::test]
async fn channel_sections_use_fresh_version_and_independent_actor_once() {
    let mut rig = setup().await;
    rig.settled().await;
    rig.mock
        .answer_next("GET", "conversationFolders", 200, &hierarchy())
        .await;
    rig.mock
        .answer_next(
            "GET",
            "/v1.0/me",
            200,
            &json!({"id":LAB_A.strip_prefix("8:orgid:").unwrap()}),
        )
        .await;
    rig.mock
        .answer_next("PATCH", "batchUpdateExpandedState", 200, &json!({}))
        .await;
    rig.handle
        .requests()
        .channel_section(teams_proto::ChannelSectionAction::Expanded {
            section: "favorites".into(),
            expanded: false,
        })
        .await
        .unwrap();
    let sent = rig.mock.received_requests().await;
    let written: Vec<_> = sent
        .iter()
        .filter(|r| r.url.path().ends_with("batchUpdateExpandedState"))
        .collect();
    assert_eq!(written.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&written[0].body).unwrap();
    assert_eq!(body["folderHierarchyVersion"], 42);
    assert_eq!(body["isExpanded"], false);
    assert!(sent.iter().any(|r| r.url.path() == "/v1.0/me"));
}
#[tokio::test]
async fn channel_sections_reject_partial_unknown_and_changed_actor_without_write() {
    for fault in ["partial", "section", "actor"] {
        let mut rig = setup().await;
        rig.settled().await;
        let mut body = hierarchy();
        if fault == "partial" {
            body["isPartialResponse"] = json!(true);
        }
        rig.mock.answer_next("GET", "conversationFolders", 200, &body).await;
        rig.mock
            .answer_next(
                "GET",
                "/v1.0/me",
                200,
                &json!({"id":LAB_B.strip_prefix("8:orgid:").unwrap()}),
            )
            .await;
        let section = if fault == "section" { "unknown" } else { "favorites" };
        assert!(
            rig.handle
                .requests()
                .channel_section(teams_proto::ChannelSectionAction::Expanded {
                    section: section.into(),
                    expanded: false
                })
                .await
                .is_err(),
            "{fault}"
        );
        assert!(
            !rig.mock
                .received_requests()
                .await
                .iter()
                .any(|r| r.method.as_str() == "PATCH")
        );
    }
}

#[tokio::test]
async fn channel_dialog_reads_reject_wrong_deleted_and_malformed_target_evidence() {
    use teams_proto::ChannelRead;
    for fault in ["wrong", "deleted", "malformed", "network", "valid"] {
        let mut rig = setup().await;
        rig.settled().await;
        let route = format!("threads/{MANAGED}");
        let body = match fault {
            "wrong" => json!({"id":TEAM}),
            "deleted" => json!({"id":MANAGED,"isDeleted":true}),
            "malformed" => json!(["not an object"]),
            _ => json!({"id":MANAGED,"properties":{"channelSettings":"{}"}}),
        };
        rig.mock
            .answer_next("GET", &route, if fault == "network" { 403 } else { 200 }, &body)
            .await;
        let result = rig
            .handle
            .requests()
            .channel_data(ChannelRead::Thread {
                channel: MANAGED.into(),
            })
            .await;
        if fault == "valid" {
            assert_eq!(result.unwrap().0["id"], MANAGED);
        } else {
            assert!(result.is_err(), "{fault}");
        }
        assert!(
            rig.mock
                .received_requests()
                .await
                .iter()
                .all(|r| r.method.as_str() == "GET")
        );
    }
}
/// Browser Teams reads a channel with no email address as `404` `{"errorCode":"NotFound"}` (capture 2026-12-01) and
/// creates one; it is an answer, not a failure. Synthetic values.
#[tokio::test]
async fn a_channel_email_read_takes_not_found_as_no_address_and_keeps_other_failures() {
    use teams_proto::{ChannelEmail, ChannelRead};
    let not_found = json!({"errorCode":"NotFound","message":"An unexpected error(Type = NotFound) occurred."});
    let address = json!({"emailAddressDetails":{"emailId":"synthetic@example.invalid"},"allowedSenders":{"allowedSenderType":"members"}});
    for (status, body, expected) in [
        (404, not_found.clone(), Ok(None)),
        (200, address, Ok(Some("synthetic@example.invalid"))),
        (403, json!({"errorCode":"Forbidden"}), Err(Some("Forbidden"))),
        (404, json!({"errorCode":"ChannelNotFound"}), Err(None)),
    ] {
        let mut rig = setup().await;
        rig.settled().await;
        rig.mock
            .answer_next("GET", &format!("channels/{MANAGED}/email"), status, &body)
            .await;
        let result = rig
            .handle
            .requests()
            .channel_data(ChannelRead::Email {
                channel: MANAGED.into(),
            })
            .await;
        let got = match &result {
            Ok(data) => Ok(ChannelEmail::read(&data.0).map(|email| email.address)),
            Err(EngineError::TeamNotChanged { code }) => Err(code.clone()),
            Err(other) => panic!("{other:?}"),
        };
        let expected = expected
            .map(|address| address.map(str::to_owned))
            .map_err(|code| code.map(str::to_owned));
        assert_eq!(got, expected, "{status} {body}");
    }
}

#[tokio::test]
async fn channel_section_remove_reconciles_absent_items_and_sends_one_versioned_present_change() {
    for present in [false, true] {
        let mut rig = setup().await;
        rig.settled().await;
        let mut body = hierarchy();
        if !present {
            body["conversationFolders"][0]["conversationFolderItems"] = json!([]);
        }
        rig.mock.answer_next("GET", "conversationFolders", 200, &body).await;
        rig.mock
            .answer_next(
                "GET",
                "/v1.0/me",
                200,
                &json!({"id":LAB_A.strip_prefix("8:orgid:").unwrap()}),
            )
            .await;
        rig.mock
            .answer_next("POST", "conversationFolders", 200, &json!({}))
            .await;
        rig.handle
            .requests()
            .channel_section(teams_proto::ChannelSectionAction::Remove {
                channel: MANAGED.into(),
            })
            .await
            .unwrap();
        let requests = rig.mock.received_requests().await;
        let sent: Vec<_> = requests
            .iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with("conversationFolders"))
            .collect();
        assert_eq!(sent.len(), usize::from(present));
        if let Some(write) = sent.first() {
            let body: serde_json::Value = serde_json::from_slice(&write.body).unwrap();
            assert_eq!(body["folderHierarchyVersion"], 42);
            assert_eq!(body["actions"][0]["action"], "RemoveItem");
        }
    }
}
#[tokio::test]
async fn private_channel_edits_follow_fresh_channel_ownership_and_exact_substrate_group() {
    const PRIVATE: &str = "00000000-0000-4000-8000-0000000000cc";
    const TENANT: &str = "00000000-0000-4000-8000-0000000000d0";
    for fault in ["valid", "not-owner", "group-mismatch", "missing-group", "unknown-type"] {
        let mut rig = setup().await;
        rig.settled().await;
        let mut body = management_context();
        body["teams"][0]["channels"][0]["channelType"] = json!(if fault == "unknown-type" { 99 } else { 1 });
        body["teams"][0]["channels"][0]["memberRole"] = json!(if fault == "not-owner" { 1 } else { 2 });
        if fault != "missing-group" {
            body["teams"][0]["channels"][0]["substrateGroupId"] = json!(PRIVATE);
        }
        fresh_context(&rig, &body).await;
        let TeamWrite::Channel(mut write) = management(teams_proto::ChannelChange::Edit {
            name: "Private renamed".into(),
            description: "Private description".into(),
        }) else {
            unreachable!()
        };
        write.target.channel_group = Some(format!(
            "OID:{}@{TENANT}",
            if fault == "group-mismatch" { GROUP } else { PRIVATE }
        ));
        rig.mock.answer_next("PATCH", "", 200, &json!({})).await;
        let result = rig.handle.requests().team_write(TeamWrite::Channel(write), None).await;
        assert_eq!(result.is_ok(), fault == "valid", "{fault}: {result:?}");
        assert_eq!(
            rig.mock
                .received_requests()
                .await
                .iter()
                .filter(|r| r.method.as_str() == "PATCH")
                .count(),
            usize::from(fault == "valid")
        );
    }
}
#[tokio::test]
async fn standard_channel_settings_email_and_archive_use_fresh_operational_context() {
    use teams_proto::ChannelChange;
    let cases = [
        (
            ChannelChange::Settings(json!({"moderationEnabled":true})),
            "PUT",
            "/properties",
        ),
        (
            ChannelChange::Archive {
                archived: true,
                site_read_only: true,
            },
            "POST",
            "/archive",
        ),
        (ChannelChange::CreateEmail, "POST", "/email"),
        (
            ChannelChange::UpdateEmail(teams_proto::EmailSenders::Domains(vec!["example.test".into()])),
            "PUT",
            "/email",
        ),
        (ChannelChange::RemoveEmail, "DELETE", "/email"),
    ];
    for (action, verb, suffix) in cases {
        let mut rig = setup().await;
        rig.settled().await;
        fresh_context(&rig, &management_context()).await;
        rig.mock.answer_next(verb, suffix, 200, &json!({})).await;
        rig.handle
            .requests()
            .team_write(management(action), None)
            .await
            .unwrap();
        assert_eq!(
            rig.mock
                .received_requests()
                .await
                .iter()
                .filter(|r| r.method.as_str() == verb && r.url.path().ends_with(suffix))
                .count(),
            1
        );
    }
}
#[tokio::test]
async fn workflow_engine_delegates_reads_and_single_attempt_mutations_to_native_routes() {
    use teams_proto::{WorkflowFailure, WorkflowRequest};
    let rig = setup().await;
    let base = "/providers/Microsoft.ProcessSimple/environments/Default-synthetic/flows";
    rig.mock.answer_next("GET", base, 200, &json!({"value":[]})).await;
    let read = rig
        .handle
        .requests()
        .workflow_request(WorkflowRequest::List {
            environment: "Default-synthetic".into(),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read, json!({"value":[]}));
    for (status, expected) in [
        (403, WorkflowFailure::Forbidden),
        (429, WorkflowFailure::Throttled),
        (503, WorkflowFailure::Service(503)),
    ] {
        rig.mock
            .answer_next("POST", "/triggers/manual/run", status, &json!({}))
            .await;
        let result = rig
            .handle
            .requests()
            .workflow_request(WorkflowRequest::Run {
                environment: "Default-synthetic".into(),
                flow: "synthetic".into(),
                trigger: "manual".into(),
            })
            .await
            .unwrap();
        assert_eq!(result, Err(expected));
    }
    assert_eq!(rig.sent(|path| path.ends_with("/triggers/manual/run")).await.len(), 3);
}

/// The team's general channel hidden for the account (its `favorite` off) on `rig`, the channel sections read as
/// `sections` (refused when `None`); the answer.
async fn hide_channel(rig: &Rig, sections: Option<&serde_json::Value>) -> Result<(), EngineError> {
    let actor = json!({"id": LAB_A.strip_prefix("8:orgid:").unwrap()});
    for _ in 0..2 {
        rig.mock.answer_next("GET", "/v1.0/me", 200, &actor).await;
    }
    rig.mock.answer_next("PUT", "/properties", 200, &json!({})).await;
    match sections {
        Some(sections) => rig.mock.answer_next("GET", "conversationFolders", 200, sections).await,
        None => rig.mock.refuse_next("GET", "conversationFolders", 403).await,
    }
    rig.mock
        .answer_next("POST", "conversationFolders", 200, &json!({}))
        .await;
    rig.handle
        .requests()
        .own_team_view(
            vec![OwnTeamView::ChannelFavorite {
                channel: TEAM.to_owned(),
                general: true,
                shown: false,
            }],
            Some(TeamChange::ChannelShown {
                team: TEAM.to_owned(),
                channel: TEAM.to_owned(),
                shown: false,
            }),
        )
        .await
}

fn shown(team: &teams_store::Team) -> bool {
    team.channels
        .iter()
        .find(|channel| channel.id == TEAM)
        .expect("the general channel")
        .shown
}

#[tokio::test]
async fn a_channel_hidden_for_the_account_leaves_its_section_and_is_listed_hidden() {
    let mut rig = setup().await;
    rig.settled().await;
    let mut sections = hierarchy();
    sections["conversationFolders"][0]["conversationFolderItems"] = json!([{"conversationId": TEAM}]);
    hide_channel(&rig, Some(&sections)).await.unwrap();
    assert!(!shown(&rig.stored_team().await));
    let sent = rig.mock.received_requests().await;
    let written: Vec<_> = sent
        .iter()
        .filter(|request| request.method.as_str() == "POST" && request.url.path().ends_with("conversationFolders"))
        .collect();
    assert_eq!(written.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&written[0].body).unwrap();
    assert_eq!(
        body["actions"],
        json!([{"action": "RemoveItem", "folderId": "favorites", "itemId": TEAM}])
    );
    assert_eq!(body["folderHierarchyVersion"], 42);
}

#[tokio::test]
async fn a_channel_whose_sections_can_t_be_read_isn_t_listed_hidden() {
    let mut rig = setup().await;
    rig.settled().await;
    let refused = hide_channel(&rig, None).await.unwrap_err();
    assert!(
        matches!(refused, EngineError::TeamNotChanged { code: None }),
        "{refused:?}"
    );
    assert!(shown(&rig.stored_team().await), "nothing changed in the list");
    let sent = rig.mock.received_requests().await;
    assert!(
        !sent
            .iter()
            .any(|request| request.method.as_str() == "POST" && request.url.path().ends_with("conversationFolders")),
        "no section write without a fresh hierarchy"
    );
}

/// A made-up PNG's first bytes: what the mock takes as a picture.
const WEBHOOK_PNG: &[u8] = b"\x89PNG\r\n\x1a\nmade-up";

fn webhook_form(name: &str, picture: teams_proto::WebhookPicture) -> teams_proto::WebhookForm {
    teams_proto::WebhookForm {
        name: name.to_owned(),
        callback_url: "https://hooks.example.test/build".to_owned(),
        description: "Tells the state of a build.".to_owned(),
        picture,
    }
}

/// The webhook steps the mock took, by method, path below its service and query: the interceptor's read and add, the
/// pictures' objects, and the definitions' and entitlements' writes.
async fn webhook_steps(rig: &Rig) -> Vec<(String, String, String)> {
    rig.sent(|path| {
        path.contains(teams_proto::INTERCEPTOR_BOT)
            || path.contains("bulkUpdateRoledMembers")
            || path.contains("/apps/definitions")
            || path.contains("/apps/entitlements")
            || (path.contains("/v1/objects") && !path.ends_with("/views/imgo"))
    })
    .await
    .into_iter()
    .map(|(method, path, query)| {
        let below = path
            .trim_start_matches(MT_PATH)
            .trim_start_matches("/api/chatsvc/amer/v1/threads");
        (method, below.to_owned(), query)
    })
    .collect()
}

/// The body of the one request the mock took with `method` on a path that ends with `end`.
async fn sent_body(rig: &Rig, method: &str, end: &str) -> serde_json::Value {
    let taken: Vec<_> = rig
        .mock
        .received_requests()
        .await
        .into_iter()
        .filter(|request| request.method.as_str() == method && request.url.path().ends_with(end))
        .collect();
    assert_eq!(taken.len(), 1, "{method} …{end}");
    serde_json::from_slice(&taken[0].body).unwrap()
}

/// A webhook write through the engine.
async fn hook_write(rig: &Rig, write: TeamWrite) -> Result<teams_core::TeamWritten, EngineError> {
    rig.handle.requests().team_write(write, None).await
}

async fn create(
    rig: &Rig,
    name: &str,
    picture: teams_proto::WebhookPicture,
) -> Result<teams_core::TeamWritten, EngineError> {
    let write = TeamWrite::CreateOutgoingWebhook {
        team: TEAM.to_owned(),
        group: GROUP.to_owned(),
        form: webhook_form(name, picture),
    };
    hook_write(rig, write).await
}

fn interceptor_read() -> (String, String, String) {
    let path = format!("/{TEAM}/members/{}", teams_proto::INTERCEPTOR_BOT);
    ("GET".to_owned(), path, String::new())
}

fn interceptor_add() -> (String, String, String) {
    let path = format!("/beta/teams/{TEAM}/bulkUpdateRoledMembers");
    ("PUT".to_owned(), path, "allowBotsInChannel=true".to_owned())
}

fn definitions_post() -> (String, String, String) {
    let path = format!("/beta/teams/{TEAM}/apps/definitions");
    ("POST".to_owned(), path, String::new())
}

#[tokio::test]
async fn a_create_adds_the_interceptor_first_uploads_the_picture_and_shows_the_token_once() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    assert!(requests.outgoing_webhooks(TEAM).await.unwrap().is_empty());

    let picture = teams_proto::WebhookPicture::Set(WEBHOOK_PNG.to_vec());
    let written = create(&rig, "Build bot", picture).await.unwrap();
    let created = written.created_webhook.expect("the create answer's webhook and token");
    assert_eq!(created.webhook.name, "Build bot");
    assert_eq!(created.token.as_str(), teams_mock::MADE_UP_TOKEN);

    let objects = ("POST".to_owned(), "/v1/objects/".to_owned(), String::new());
    let steps = webhook_steps(&rig).await;
    assert_eq!(steps.len(), 5, "{steps:?}");
    assert_eq!(steps[..3], [interceptor_read(), interceptor_add(), objects]);
    assert!(
        steps[3].0 == "PUT" && steps[3].1.ends_with("/content/imgpsh"),
        "{steps:?}"
    );
    assert_eq!(steps[4], definitions_post());
    let add = sent_body(&rig, "PUT", "bulkUpdateRoledMembers").await;
    assert_eq!(
        add,
        json!({"users": [{"mri": teams_proto::INTERCEPTOR_BOT, "role": 1}], "groupId": GROUP})
    );
    let object = sent_body(&rig, "POST", "/v1/objects/").await;
    assert_eq!(object["sharingMode"], "Unknown");
    assert_eq!(object["permissions"], json!({TEAM: ["read"]}));
    let manifest = sent_body(&rig, "POST", "/apps/definitions").await;
    assert_eq!(
        (manifest["id"].as_str(), manifest["customBots"][0]["secret"].as_str()),
        (Some(""), Some(""))
    );
    let url = manifest["largeImageUrl"].as_str().unwrap_or_default().to_owned();
    assert!(
        url.starts_with("https://us-api.asm.skype.com/v1/objects/") && url.ends_with("/views/imgo"),
        "{url}"
    );

    let listed = requests.outgoing_webhooks(TEAM).await.unwrap();
    assert_eq!(listed.len(), 1);
    let hook = &listed[0];
    assert_eq!((hook.name.as_str(), hook.can_manage), ("Build bot", true));
    assert_eq!(hook.id, created.webhook.id);
    assert_eq!(hook.callback_url.as_deref(), Some("https://hooks.example.test/build"));
    assert_eq!(hook.picture_url.as_deref(), Some(url.as_str()));
    let known = requests.known_bot_app(hook.mri.clone()).await.unwrap();
    assert_eq!(known.map(|app| app.app.name), Some("Build bot".to_owned()));
    let read = requests.message_picture(url).await.unwrap().expect("the picture");
    assert_eq!(read.bytes, WEBHOOK_PNG);
}

#[tokio::test]
async fn a_create_on_a_team_with_the_interceptor_sends_only_the_definition() {
    let rig = setup().await;
    rig.mock.add_webhook_interceptor(TEAM);
    create(&rig, "Build bot", teams_proto::WebhookPicture::Keep)
        .await
        .unwrap();
    assert_eq!(webhook_steps(&rig).await, [interceptor_read(), definitions_post()]);
    let manifest = sent_body(&rig, "POST", "/apps/definitions").await;
    assert_eq!(
        (manifest["smallImageUrl"].as_str(), manifest["largeImageUrl"].as_str()),
        (Some(""), Some(""))
    );
}

#[tokio::test]
async fn a_wrong_picture_or_a_failed_membership_read_makes_nothing_and_a_tokenless_answer_shows_no_token() {
    let rig = setup().await;
    for picture in [b"GIF89a made-up".to_vec(), [WEBHOOK_PNG, &vec![0; 30 * 1024]].concat()] {
        let refused = create(&rig, "Build bot", teams_proto::WebhookPicture::Set(picture)).await;
        assert!(
            matches!(&refused, Err(EngineError::TeamNotChanged { code: Some(code) }) if code == teams_proto::WEBHOOK_PICTURE_REFUSED),
            "{refused:?}"
        );
    }
    assert!(webhook_steps(&rig).await.is_empty(), "refused before any request");

    rig.mock.refuse_next("GET", teams_proto::INTERCEPTOR_BOT, 500).await;
    let refused = create(&rig, "Build bot", teams_proto::WebhookPicture::Keep).await;
    assert!(
        matches!(refused, Err(EngineError::TeamNotChanged { code: None })),
        "{refused:?}"
    );
    assert_eq!(
        webhook_steps(&rig).await,
        [interceptor_read()],
        "no write after a failed read"
    );

    rig.mock.add_webhook_interceptor(TEAM);
    rig.mock
        .answer_next(
            "POST",
            "/apps/definitions",
            201,
            &json!({"id": "made-up-hook-9", "customBots": [{}]}),
        )
        .await;
    let tokenless = create(&rig, "Build bot", teams_proto::WebhookPicture::Keep).await;
    assert!(
        matches!(&tokenless, Ok(written) if written.created_webhook.is_none()),
        "a create the service took is not a failure: {tokenless:?}"
    );
}

#[tokio::test]
async fn an_edit_puts_the_whole_definition_with_the_token_and_a_remove_takes_the_app_off() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let id = rig.mock.add_outgoing_webhook(TEAM, "Build bot", true);
    rig.mock.set_outgoing_webhook_picture(&id, WEBHOOK_PNG.to_vec());
    let hook = requests.outgoing_webhooks(TEAM).await.unwrap().remove(0);
    assert!(hook.picture_url.is_some());

    let kept = TeamWrite::ChangeOutgoingWebhook {
        team: TEAM.to_owned(),
        webhook: Box::new(hook.clone()),
        form: webhook_form("Builds", teams_proto::WebhookPicture::Keep),
    };
    hook_write(&rig, kept).await.unwrap();
    let put = sent_body(&rig, "PUT", &format!("/apps/definitions/{id}")).await;
    assert_eq!(put["id"], id.as_str());
    assert_eq!(put["customBots"][0]["secret"], teams_mock::MADE_UP_TOKEN);
    assert_eq!(put["customBots"][0]["endpointUrl"], "https://hooks.example.test/build");
    assert_eq!(
        put["largeImageUrl"].as_str(),
        hook.picture_url.as_deref(),
        "a kept picture is sent again"
    );
    assert_eq!(put["longDescription"], "Tells the state of a build.");
    let changed = requests.outgoing_webhooks(TEAM).await.unwrap().remove(0);
    assert_eq!(changed.name, "Builds");

    let removed = TeamWrite::ChangeOutgoingWebhook {
        team: TEAM.to_owned(),
        webhook: Box::new(changed.clone()),
        form: webhook_form("Builds", teams_proto::WebhookPicture::Remove),
    };
    hook_write(&rig, removed).await.unwrap();
    assert_eq!(
        requests.outgoing_webhooks(TEAM).await.unwrap()[0].picture_url,
        None,
        "empty image URLs"
    );

    let new_picture = TeamWrite::ChangeOutgoingWebhook {
        team: TEAM.to_owned(),
        webhook: Box::new(changed),
        form: webhook_form("Builds", teams_proto::WebhookPicture::Set(WEBHOOK_PNG.to_vec())),
    };
    hook_write(&rig, new_picture).await.unwrap();
    let pictured = requests.outgoing_webhooks(TEAM).await.unwrap().remove(0);
    let url = pictured.picture_url.expect("the new picture");
    assert_eq!(
        requests
            .message_picture(url)
            .await
            .unwrap()
            .map(|read| read.bytes.clone()),
        Some(WEBHOOK_PNG.to_vec())
    );

    let remove = TeamWrite::RemoveApp {
        team: TEAM.to_owned(),
        app: id.clone(),
    };
    hook_write(&rig, remove).await.unwrap();
    assert!(requests.outgoing_webhooks(TEAM).await.unwrap().is_empty());
    let writes: Vec<_> = webhook_steps(&rig)
        .await
        .into_iter()
        .filter(|(method, path, _)| method != "GET" && path.starts_with("/beta"))
        .map(|(method, path, _)| (method, path))
        .collect();
    let one = format!("/beta/teams/{TEAM}/apps/definitions/{id}");
    assert_eq!(
        writes,
        [
            ("PUT".to_owned(), one.clone()),
            ("PUT".to_owned(), one.clone()),
            ("PUT".to_owned(), one),
            (
                "DELETE".to_owned(),
                format!("/beta/teams/{TEAM}/apps/entitlements/{id}")
            ),
        ],
        "no interceptor step on an edit"
    );
}

#[tokio::test]
async fn a_member_sees_a_webhook_without_its_address_or_token_and_can_t_change_it() {
    let rig = setup().await;
    let requests = rig.handle.requests();
    let _ = rig.mock.add_outgoing_webhook(TEAM, "Lunch", false);
    let listed = requests.outgoing_webhooks(TEAM).await.unwrap();
    assert_eq!(listed.len(), 1);
    let lunch = &listed[0];
    assert!(!lunch.can_manage);
    assert_eq!((lunch.callback_url.as_ref(), lunch.token.as_ref()), (None, None));
    let edit = TeamWrite::ChangeOutgoingWebhook {
        team: TEAM.to_owned(),
        webhook: Box::new(lunch.clone()),
        form: webhook_form("Lunch", teams_proto::WebhookPicture::Keep),
    };
    let refused = hook_write(&rig, edit).await;
    assert!(
        matches!(refused, Err(EngineError::TeamNotChanged { code: None })),
        "{refused:?}"
    );
    assert!(webhook_steps(&rig).await.is_empty(), "no edit without the token");

    rig.mock.refuse_next("POST", "aggregatedEntitlements", 500).await;
    assert!(
        requests.outgoing_webhooks(TEAM).await.unwrap().is_empty(),
        "an unreadable list is none"
    );
}
