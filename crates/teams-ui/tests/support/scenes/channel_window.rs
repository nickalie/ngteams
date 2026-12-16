//! Offline synthetic channel surfaces, rendered in the private UI sandbox in Teams Light and Dark.
#[expect(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "shared synthetic view-test engine, no live requests"
)]
#[path = "../../common/mod.rs"]
mod common;
use common::{FakeCore, FakeEvents, LAB_A, LAB_B};
use gpui::{App, AppContext as _, Entity, Window};
use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, atomic::AtomicUsize},
    time::Duration,
};
use teams_store::{ChannelKind, Team, TeamChannel};
use teams_ui::{
    Bridge, Core, Models, ViewTrace,
    channel_menu::ChannelChoice,
    chat_view::ChatView,
    settings::{Settings, SettingsModel},
    shell::{Shell, ShellParts},
    theme::{Appearance, DARK_KEY, LIGHT_KEY},
};
use tokio::sync::mpsc;
#[path = "../window_fixture.rs"]
mod fixture;
use fixture::{Running, Sandbox, SandboxResult, sandbox_or_skip};
const CHILD: &str = "TEAMS_UI_CHANNEL_WINDOW_TEST";
const TEAM: &str = "19:synthetic-team@thread.tacv2";
const CHANNEL: &str = "19:synthetic-channel@thread.tacv2";
const SURFACES: [&str; 13] = [
    "menu",
    "notifications",
    "edit",
    "manage",
    "members",
    "email",
    "archive",
    "delete",
    "new-section",
    "email-post",
    "selected-post",
    "selected-card",
    "selected-reply",
];
const POST: &str = "1760000100000";
const CARD: &str = "1760000200000";
const REPLY: &str = "1760000300000";
/// How many rows and columns of the messages area a press is tried on.
const PRESSES: (u16, u16) = (200, 12);
fn post(id: &str, sender: &str, name: &str, content: &str, at: i64) -> teams_store::Message {
    teams_store::Message {
        conversation_id: CHANNEL.to_owned(),
        id: id.to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(sender.to_owned()),
        sender_name: Some(name.to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: content.to_owned(),
        properties: None,
        arrival_time: at,
        compose_time: Some(at),
        edit_time: None,
        delete_time: None,
    }
}
/// A post with a subject, a bot's card and a reply to the post.
fn selection_posts() -> Vec<teams_store::Message> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let activity = serde_json::json!({"type": "message/card", "attachments": [{
        "contentType": "application/vnd.microsoft.card.adaptive",
        "content": {"type": "AdaptiveCard", "body": [
            {"type": "TextBlock", "text": "Made-up build alert", "weight": "Bolder", "wrap": true},
            {"type": "FactSet", "facts": [
                {"title": "State", "value": "All checks are good"}, {"title": "Branch", "value": "made-up"}]},
            {"type": "TextBlock", "text": "The last line of the card", "wrap": true}
        ]}
    }]});
    let card = format!(
        "<URIObject type=\"SWIFT.1\">Card<Swift b64=\"{}\"></Swift></URIObject>",
        STANDARD.encode(activity.to_string())
    );
    vec![
        post(
            REPLY,
            LAB_A,
            "Alex Morgan",
            "<p>I read the made-up notes and they look good</p>",
            1_760_000_300_000,
        ),
        teams_store::Message {
            message_type: "RichText/Media_Card".to_owned(),
            ..post(
                CARD,
                "28:358f0194-6b0e-4dd3-af35-c24fe8a9ec87",
                "Workflows",
                &card,
                1_760_000_200_000,
            )
        },
        teams_store::Message {
            properties: Some(r#"{"subject":"Made-up release notes"}"#.to_owned()),
            ..post(
                POST,
                LAB_B,
                "Sam Rivera",
                "<p>The notes are ready for review.</p><ul><li>First point</li><li>Second point</li></ul>",
                1_760_000_100_000,
            )
        },
    ]
}
/// A post that came by email (the synthetic fixture `tests/fixtures/chatsvc/email-post.json`), a plain post and a
/// plain post with a table.
fn email_posts() -> Vec<teams_store::Message> {
    let fixture: serde_json::Value = serde_json::from_str(
        &include_str!("../../../../../tests/fixtures/chatsvc/email-post.json")
            .replace("<guid:c>", "00000000-0000-4000-8000-00000000000c")
            .replace("<region>", "amer"),
    )
    .unwrap_or_default();
    let read_back = &fixture["read_back"];
    let now = chrono::Utc::now().timestamp_millis();
    let email = teams_store::Message {
        properties: Some(read_back["properties"].to_string()),
        ..post(
            &(now - 60_000).to_string(),
            "8:orgid:00000000-0000-4000-8000-00000000000c",
            read_back["imdisplayname"].as_str().unwrap_or_default(),
            read_back["content"].as_str().unwrap_or_default(),
            now - 60_000,
        )
    };
    let plain = post(
        &(now - 3_600_000).to_string(),
        LAB_B,
        "Sam Rivera",
        "<p>The release notes are ready for review.</p>",
        now - 3_600_000,
    );
    // a plain post with a table and a blank line, drawn by the same rich text as an email's body
    let table = post(
        &(now - 1_800_000).to_string(),
        LAB_B,
        "Sam Rivera",
        "<p>Status of the made-up release:</p><br><table><tr><th>Area</th><th>State</th></tr>\
         <tr><td>Notes</td><td>Ready</td></tr><tr><td>Build</td><td>Waiting</td></tr></table>",
        now - 1_800_000,
    );
    vec![email, table, plain]
}
fn say(text: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}
pub(super) fn main() -> ExitCode {
    let result = match std::env::var(CHILD) {
        Ok(value) => child(&value),
        Err(_) => parent(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("channel window: {error}");
            ExitCode::FAILURE
        }
    }
}
fn shots() -> io::Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}
fn parent() -> SandboxResult {
    let Some(sandbox) = sandbox_or_skip("channel menu surfaces")? else {
        return Ok(());
    };
    for (theme, name) in [(LIGHT_KEY, "light"), (DARK_KEY, "dark")] {
        for surface in SURFACES {
            shot(&sandbox, theme, name, surface).map_err(|error| format!("{error}{}", sandbox.logs()))?;
        }
    }
    Ok(())
}
fn shot(sandbox: &Sandbox, theme: &str, name: &str, surface: &str) -> SandboxResult {
    let mode = format!("{theme}:{surface}");
    let child = sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD, &mode)])?;
    let mut running = Running::new(child)?;
    running
        .line_where(Duration::from_secs(90), |line| line == "ready")
        .map_err(|error| running.fail(&format!("no ready: {error:?}")))?;
    let file = format!("channel-{surface}-{name}.png");
    let png = sandbox.screenshot(&file, true)?;
    let kept = shots()?.join(&file);
    fs::copy(png, &kept)?;
    say(&format!("shot {}", kept.display()));
    sandbox.close_window()?;
    let (status, stderr) = running.finish(Duration::from_secs(20))?;
    if !status.success() {
        return Err(format!("child {status}: {stderr}").into());
    }
    Ok(())
}
fn after_frames(window: &Window, n: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        #[cfg(windows)]
        if !fixture::scene_activated(window) {
            after_frames(window, n, done);
            window.refresh();
            return;
        }
        if n <= 1 {
            done(window, cx);
        } else {
            after_frames(window, n - 1, done);
        }
    });
}
fn team(private: bool) -> Team {
    Team {
        id: TEAM.to_owned(),
        name: "Product design".to_owned(),
        owner: true,
        group_id: Some("synthetic-group".to_owned()),
        about: teams_store::TeamAbout {
            tenant: "synthetic-tenant".to_owned(),
            ..teams_store::TeamAbout::default()
        },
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
                name: "Planning".to_owned(),
                general: false,
                kind: if private {
                    ChannelKind::Private
                } else {
                    ChannelKind::Standard
                },
                shown: true,
                about: teams_store::ChannelAbout {
                    description: "Plan upcoming releases and share progress with the team.".to_owned(),
                    owner: true,
                    group: private.then(|| "synthetic-channel-group".to_owned()),
                    ..teams_store::ChannelAbout::default()
                },
            },
        ],
        ..Team::default()
    }
}
fn child(value: &str) -> SandboxResult {
    fixture::window_allowed()?;
    let (theme, surface) = value.split_once(':').ok_or("bad child mode")?;
    let theme = if theme == DARK_KEY { DARK_KEY } else { LIGHT_KEY };
    let surface = surface.to_owned();
    let application = fixture::application().with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = open(theme, surface, cx) {
            eprintln!("channel window open: {error}");
            cx.quit();
        }
    });
    Ok(())
}
/// The fake engine with the team, its people and the messages `surface` shows.
fn seeded_core(team: &Team, surface: &str) -> Arc<FakeCore> {
    let core = Arc::new(FakeCore::default());
    *core.teams.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(vec![team.clone()]);
    *core
        .team_roster
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        vec![member(LAB_A, "Alex Morgan", true), member(LAB_B, "Sam Rivera", false)];
    let messages = if surface.starts_with("selected-") {
        core.roots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                CHANNEL.to_owned(),
                [(POST, POST), (CARD, CARD), (REPLY, POST)]
                    .map(|(id, root)| (id.to_owned(), root.to_owned()))
                    .to_vec(),
            );
        selection_posts()
    } else {
        email_posts()
    };
    core.messages
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(CHANNEL.to_owned(), messages);
    core.names
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(LAB_A.to_owned(), "Alex Morgan".to_owned());
    core
}
fn open(theme: &'static str, surface: String, cx: &mut App) -> gpui::Result<()> {
    let team = team(surface == "members");
    let core = seeded_core(&team, &surface);
    let (events, received) = mpsc::unbounded_channel();
    let models = Models::new(cx);
    let source = FakeEvents {
        events: received,
        shutdowns: Arc::new(AtomicUsize::new(0)),
    };
    let shared: Arc<dyn Core> = core;
    let bridge = cx.new(|cx| Bridge::start(source, shared, models.clone(), cx));
    let settings = Settings {
        appearance: Appearance {
            follow_system: false,
            theme,
            ..Appearance::default()
        },
        ..Settings::default()
    };
    let parts = ShellParts {
        core: bridge.read(cx).core(),
        models,
        settings: cx.new(|_| SettingsModel::in_memory(settings)),
        trace: Arc::new(ViewTrace::off()),
    };
    let window = teams_ui::window::open(cx, "ngteams-channel-surface-test", "Channel management".into(), parts)?;
    let root =
        teams_ui::window::content(window, cx).ok_or_else(|| std::io::Error::other("missing channel test shell"))?;
    let shell = root
        .read(cx)
        .shell_in(cx)
        .cloned()
        .ok_or_else(|| std::io::Error::other("missing channel test shell"))?;
    window.update(cx, |_, window, _| {
        after_frames(window, 30, move |window, cx| {
            let selected = match surface.as_str() {
                "selected-post" => Some(POST),
                "selected-card" => Some(CARD),
                "selected-reply" => Some(REPLY),
                _ => None,
            };
            if let Some(id) = selected {
                return select_in(&shell, id, window, cx);
            }
            if surface == "email-post" {
                shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx));
            } else if surface == "menu" {
                let teams = shell.read(cx).teams().clone();
                teams.update(cx, |teams, cx| teams.open_channel_menu(CHANNEL, window, cx));
            } else {
                let choice = match surface.as_str() {
                    "notifications" => ChannelChoice::Notifications,
                    "edit" => ChannelChoice::Edit,
                    "manage" | "members" => ChannelChoice::Manage,
                    "email" => ChannelChoice::Email,
                    "archive" => ChannelChoice::Archive,
                    "delete" => ChannelChoice::Delete,
                    _ => ChannelChoice::NewSection,
                };
                let channel = team.channels[1].clone();
                shell.update(cx, |shell, cx| {
                    shell.channel_chosen(&team, &channel, choice, window, cx);
                });
            }
            after_frames(window, 30, |_, _| say("ready"));
        });
    })?;
    std::mem::forget((bridge, events));
    Ok(())
}
/// Opens the channel (and the post's thread, for the reply), drags over message `id`'s text, then says "ready"; quits
/// when nothing is selected.
fn select_in(shell: &Entity<Shell>, id: &'static str, window: &mut Window, cx: &mut App) {
    shell.update(cx, |shell, cx| shell.open_channel_id(CHANNEL.to_owned(), window, cx));
    let shell = shell.clone();
    after_frames(window, 30, move |window, cx| {
        let Some(channel) = shell.read(cx).channel().cloned() else {
            return quit("no channel is open", cx);
        };
        if id == REPLY {
            channel.update(cx, |channel, cx| channel.open_thread(POST.to_owned(), window, cx));
        }
        window.refresh();
        after_frames(window, 30, move |window, cx| {
            let channel = channel.read(cx);
            let view = channel
                .thread()
                .map_or_else(|| channel.posts(), |(_, view)| view)
                .clone();
            if !drag_over(&view, id, window, cx) {
                return quit("no drag selected the message's text", cx);
            }
            window.refresh();
            after_frames(window, 10, |_, _| say("ready"));
        });
    });
}
fn quit(why: &str, cx: &mut App) {
    eprintln!("channel window: {why}");
    cx.quit();
}
/// Drags from the first place, from the top, that starts a selection in message `id` to the last that ends it there.
fn drag_over(view: &Entity<ChatView>, id: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(area) = view.read(cx).messages_area().get() else {
        return false;
    };
    let inside = |cx: &App| {
        let range = view.read(cx).text_selection().range();
        range.is_some_and(|(from, to)| from.message.id == id && to.message.id == id)
    };
    let at = |row: u16, column: u16| {
        let across = gpui::px(f32::from(column) * 24.0 + 12.0);
        let down = gpui::px(f32::from(row) * 4.0 + 2.0);
        gpui::point(area.left() + across, area.top() + down)
    };
    let (rows, columns) = PRESSES;
    let press = (0..rows)
        .flat_map(|row| (0..columns).map(move |column| at(row, column)))
        .filter(|from| area.contains(from))
        .find(|from| {
            drag(*from, gpui::point(from.x + gpui::px(40.0), from.y), window, cx);
            inside(cx)
        });
    let Some(press) = press else { return false };
    (0..rows)
        .rev()
        .map(|row| gpui::point(area.right() - gpui::px(40.0), at(row, 0).y))
        .filter(|to| area.contains(to) && to.y > press.y)
        .any(|to| {
            drag(press, to, window, cx);
            inside(cx)
        })
}
/// A drag with the left button, let go outside the window so that it clicks nothing.
fn drag(from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
    let button = gpui::MouseButton::Left;
    let modifiers = gpui::Modifiers::none();
    for event in [
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: from,
            button,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position: to,
            pressed_button: Some(button),
            modifiers,
        }),
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: gpui::point(gpui::px(-50.0), gpui::px(-50.0)),
            button,
            modifiers,
            click_count: 1,
        }),
    ] {
        window.dispatch_event(event, cx);
    }
}
fn member(mri: &str, name: &str, owner: bool) -> teams_core::TeamMember {
    teams_core::TeamMember {
        mri: mri.to_owned(),
        name: name.to_owned(),
        email: None,
        title: None,
        location: None,
        owner,
        guest: false,
        moderator: false,
    }
}
