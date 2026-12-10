//! QA of tasks 1401 and 1463: the views that must fit a narrow window, a larger font and longer Russian words (the
//! calendar's toolbar in the work week and the month, "Your teams and channels", a team's settings with its last tab
//! chosen, a message's More options), drawn in the private UI sandbox at two screen widths, in Russian and in English, at the default and the
//! largest font, in Teams Light, and at 900 px and the largest font in Teams Dark too. Each window is a child over the
//! fake engine (`common`); the parent keeps each screenshot as
//! `target/ui-shots/qa-l10n-fit-<width>-<language>-<font>[-dark]-<surface>.png`. All values are made up and nothing
//! leaves the process.
//!
//! Without weston 15, niri or `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

#[expect(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "the shared fake engine of the view tests (test code, which unwraps): its test-context rig and trace \
              capture serve them, not a window; this binary runs without the test harness, so not as `cfg(test)`"
)]
#[path = "../../common/mod.rs"]
mod common;

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use std::{fs, mem};

use chrono::NaiveDate;
use common::{FakeCore, FakeEvents};
use gpui::{App, AppContext as _, Entity, Window};
use teams_store::{ChannelKind, Message, Team, TeamAbout, TeamChannel};
use teams_ui::calendar::Mode;
use teams_ui::desktop::{Desktop, DesktopParts};
use teams_ui::l10n::{Choice, Language};
use teams_ui::manage_team::ManageTab;
use teams_ui::settings::{Settings, SettingsModel};
use teams_ui::shell::{Shell, ShellParts};
use teams_ui::theme::{Appearance, DARK_KEY, FONT_SIZES, LIGHT_KEY};
use teams_ui::{Bridge, Core, Models, ViewTrace};
use tokio::sync::mpsc;
#[path = "../window_fixture.rs"]
#[expect(dead_code, reason = "the shared fixture's unsized sandbox serves the other scenes")]
mod fixture;
use fixture::{Running, Sandbox, SandboxResult, sized_sandbox_or_skip};

/// Which mode the child runs in: `<language>:<font>[-dark]:<surface>`.
const CHILD_ENV: &str = "TEAMS_UI_QA_L10N_FIT_WINDOW";
const APP_ID: &str = "ngteams-qa-l10n-fit-test";
const STARTUP: Duration = Duration::from_secs(90);
const WAIT: Duration = Duration::from_secs(20);
const FRAMES: usize = 30;
const WIDTHS: [u32; 2] = [1280, 900];
const HEIGHT: u32 = 800;
const LANGUAGES: [&str; 2] = ["ru", "en"];
const FONTS: [&str; 2] = ["default", "largest"];
/// The narrow window's largest font, in Teams Dark as well.
const DARK: &str = "largest-dark";
const SURFACES: [&str; 5] = [
    "calendar",
    "calendar-month",
    "teams-page",
    "team-settings",
    "message-menu",
];
const ALPHA: &str = "19:team0001@thread.tacv2";
const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV) {
        Ok(mode) => child(&mode),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa l10n fit window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// Where the offline runs' screenshots are kept: `target/ui-shots/`, never committed.
fn shots_dir() -> io::Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn parent() -> SandboxResult {
    for width in WIDTHS {
        let Some(sandbox) = sized_sandbox_or_skip("teams-ui qa l10n fit window", Some((width, HEIGHT)))? else {
            return Ok(());
        };
        let dark = (width == 900).then_some(DARK);
        for language in LANGUAGES {
            for font in FONTS.into_iter().chain(dark) {
                for surface in SURFACES {
                    let mode = format!("{language}:{font}:{surface}");
                    shot(&sandbox, width, &mode)
                        .map_err(|error| format!("{width} {mode}: {error}{}", sandbox.logs()))?;
                }
            }
        }
    }
    say("teams-ui qa l10n fit window: ok");
    Ok(())
}

fn shot(sandbox: &Sandbox, width: u32, mode: &str) -> SandboxResult {
    let child = sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD_ENV, mode)])?;
    let mut running = Running::new(child)?;
    running
        .line_where(STARTUP, |line| line == "ready")
        .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
    let file = format!("qa-l10n-fit-{width}-{}.png", mode.replace(':', "-"));
    let png = sandbox.screenshot(&file, false)?;
    let kept = shots_dir()?.join(&file);
    fs::copy(&png, &kept)?;
    say(&format!("shot {}", kept.display()));
    sandbox.close_window()?;
    let (status, stderr) = running.finish(WAIT)?;
    if !status.success() {
        return Err(format!("the child exited {status}: {stderr}").into());
    }
    Ok(())
}

// --- the child: the app's window over the fake engine ---

fn team() -> Team {
    let channel = |id: String, name: &str, general: bool| TeamChannel {
        id,
        name: name.to_owned(),
        general,
        kind: ChannelKind::Standard,
        about: teams_store::ChannelAbout::default(),
        shown: true,
    };
    Team {
        id: ALPHA.to_owned(),
        name: "Alpha".to_owned(),
        group_id: Some("00000000-0000-4000-8000-0000000000aa".to_owned()),
        owner: true,
        can_add_channel: true,
        can_add_private_channel: true,
        about: TeamAbout {
            description: "Made up".to_owned(),
            people: 3,
            ..TeamAbout::default()
        },
        channels: vec![
            channel(ALPHA.to_owned(), "General", true),
            channel(format!("{ALPHA}-two"), "Made-up Channel", false),
        ],
        ..Team::default()
    }
}

/// A made-up message of the a–b chat from b, whose menu offers Mark as unread.
fn theirs() -> Message {
    Message {
        conversation_id: AB.to_owned(),
        id: "1".to_owned(),
        version: 1,
        client_message_id: None,
        sender: Some(common::LAB_B.to_owned()),
        sender_name: Some("Lab Bee".to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: "<p>theirs, made up</p>".to_owned(),
        properties: None,
        arrival_time: 1_767_268_800_000,
        compose_time: Some(1_767_268_800_000),
        edit_time: None,
        delete_time: None,
    }
}

fn child(mode: &str) -> SandboxResult {
    fixture::window_allowed()?;
    let mut parts = mode.splitn(3, ':');
    let (Some(language), Some(font), Some(surface)) = (parts.next(), parts.next(), parts.next()) else {
        return Err("bad child mode".into());
    };
    let language = if language == "ru" {
        Language::Russian
    } else {
        Language::English
    };
    let font_size = if font.starts_with("largest") {
        *FONT_SIZES.end()
    } else {
        Appearance::default().font_size
    };
    let theme = if font.ends_with("-dark") { DARK_KEY } else { LIGHT_KEY };
    let settings = Settings {
        language: Choice::Fixed(language),
        appearance: Appearance {
            follow_system: false,
            theme,
            font_size,
            ..Appearance::default()
        },
        ..Settings::default()
    };
    teams_ui::l10n::start(settings.language);
    let surface = surface.to_owned();
    let application = fixture::application().with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = open(settings, &surface, cx) {
            eprintln!("failed to open the window: {error:#}");
            cx.quit();
        }
    });
    Ok(())
}

fn engine(cx: &mut App) -> (Arc<dyn Core>, Models) {
    let core = Arc::new(FakeCore::default());
    *core.teams.lock().unwrap_or_else(PoisonError::into_inner) = Some(vec![team()]);
    core.messages
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(AB.to_owned(), vec![theirs()]);
    let (events, received) = mpsc::unbounded_channel();
    let source = FakeEvents {
        events: received,
        shutdowns: Arc::new(AtomicUsize::new(0)),
    };
    let models = Models::new(cx);
    let shared: Arc<dyn Core> = core;
    let bridge: Entity<Bridge> = cx.new(|cx| Bridge::start(source, shared, models.clone(), cx));
    let core = bridge.read(cx).core();
    // the bridge and the event channel live as long as the app
    mem::forget((bridge, events));
    (core, models)
}

fn open(settings: Settings, surface: &str, cx: &mut App) -> gpui::Result<()> {
    let (core, models) = engine(cx);
    let shell = ShellParts {
        core,
        models,
        settings: cx.new(|_| SettingsModel::in_memory(settings)),
        trace: Arc::new(ViewTrace::off()),
    };
    let desktop = cx.new(|cx| {
        Desktop::new(
            DesktopParts {
                app_id: APP_ID,
                app_name: "Teams (test)".into(),
                title: "Russian fit".into(),
                shell,
                account_name: "Aye Work".into(),
                account_detail: "aye@example.test".into(),
                account_server: None,
                can_add: false,
                ringer: None,
                pictures_dir: None,
            },
            cx,
        )
    });
    let window = desktop.update(cx, Desktop::open_window)?;
    // the desktop lives as long as the app
    mem::forget(desktop);
    let surface = surface.to_owned();
    window.update(cx, |_, window, _| {
        after_frames(window, FRAMES, move |window, cx| {
            if !show(&surface, window, cx) {
                say("no shell");
                cx.quit();
                return;
            }
            window.refresh();
            after_frames(window, FRAMES, |_, _| say("ready"));
        });
    })?;
    Ok(())
}

/// Puts the window in `surface`'s state; false when the window shows no shell.
fn show(surface: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shown_shell(window, cx) else {
        return false;
    };
    shell.update(cx, |shell, cx| match surface {
        "calendar" | "calendar-month" => {
            shell.show_calendar(window, cx);
            let mode = if surface == "calendar" {
                Mode::WorkWeek
            } else {
                Mode::Month
            };
            shell.calendar_view().update(cx, |view, cx| {
                if let Some(date) = NaiveDate::from_ymd_opt(2026, 12, 9) {
                    view.go_to(date, cx);
                }
                view.set_mode(mode, cx);
            });
        }
        "teams-page" => shell.open_teams_page(window, cx),
        "message-menu" => {
            shell.open_chat(AB.to_owned(), window, cx);
            if let Some(chat) = shell.chat().cloned() {
                chat.update(cx, |chat, cx| {
                    chat.select(Some("1".to_owned()), cx);
                    chat.toggle_options("1", cx);
                });
            }
        }
        _ => shell.open_manage_team(ALPHA.to_owned(), ManageTab::Tags, window, cx),
    });
    true
}

/// The shell `window` shows, read from the window itself (its handle can't be read while it draws).
fn shown_shell(window: &Window, cx: &App) -> Option<Entity<Shell>> {
    let kit = window.root::<teams_ui::window::KitRoot>()??;
    let root = kit.read(cx).view().clone().downcast::<teams_ui::Root>().ok()?;
    root.read(cx).shell_in(cx).cloned()
}

fn after_frames(window: &Window, frames: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        if frames <= 1 {
            done(window, cx);
        } else {
            after_frames(window, frames - 1, done);
        }
    });
}
