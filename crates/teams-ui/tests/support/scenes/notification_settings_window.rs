//! Settings > Notifications and activity, drawn on the real platform in the UI sandbox (`harness = false`: GPUI runs
//! on the process's main thread), for its screenshots: the app's window over the fake engine (`common`), which answers
//! Teams' default notification settings and two followed people. The test runs itself again inside the sandbox once
//! per theme (Teams Light, Teams Dark) and part: the page scrolled down step by step, then "Manage status
//! notifications". The parent screenshots each window into `target/ui-shots/notification-settings-*.png`.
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
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::{fs, mem};

use common::{FakeCore, FakeEvents, LAB_A, LAB_B};
use gpui::{App, AppContext as _, Entity, Window};
use teams_core::{Availability, Event, NameFrom, Person, StatusFollow};
use teams_ui::settings::{Settings, SettingsModel};
use teams_ui::settings_view::{Page, SettingsView};
use teams_ui::shell::{Shell, ShellParts};
use teams_ui::theme::{Appearance, DARK_KEY, LIGHT_KEY};
use teams_ui::{Bridge, Core, Models, ViewTrace};
use tokio::sync::mpsc;
#[path = "../window_fixture.rs"]
#[expect(dead_code, reason = "the shared fixture's unsized sandbox serves the other scenes")]
mod fixture;
use fixture::{Running, Sandbox, SandboxResult, sized_sandbox_or_skip};

/// Which mode the child runs in: `<theme key>:<part>`.
const CHILD_ENV: &str = "TEAMS_UI_NOTIFICATION_SETTINGS_WINDOW_TEST";
/// The child window's Wayland app id.
const APP_ID: &str = "ngteams-notification-settings-test";
/// The screen, as the Teams shots were taken.
const SCREEN: (u32, u32) = (1440, 900);
/// How far each part scrolls past the one before, px.
const STEP: f32 = 650.0;
/// The page's parts: scrolled by `STEP` each, then the status page.
const PARTS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "status"];
/// From the child's start to its `ready`.
const STARTUP: Duration = Duration::from_secs(90);
/// Anything else the parent waits for.
const WAIT: Duration = Duration::from_secs(20);
/// Frames the window presents between steps.
const FRAMES: usize = 30;
/// A third person: someone followed beside b.
const LAB_D: &str = "8:orgid:00000000-0000-4000-8000-00000000000d";

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV) {
        Ok(mode) => child(&mode),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("notification settings window test: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Prints `line` to stdout at once.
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
    let Some(sandbox) = sized_sandbox_or_skip("teams-ui notification settings window", Some(SCREEN))? else {
        return Ok(());
    };
    for (theme, name) in [(LIGHT_KEY, "light"), (DARK_KEY, "dark")] {
        for part in PARTS {
            shot(&sandbox, theme, &format!("{name}-{part}"), part)
                .map_err(|error| format!("{error}{}", sandbox.logs()))?;
        }
    }
    say("teams-ui notification settings window: ok");
    Ok(())
}

/// Runs the child in `theme` showing `part`, and screenshots its window as `notification-settings-<name>.png`.
fn shot(sandbox: &Sandbox, theme: &str, name: &str, part: &str) -> SandboxResult {
    let mode = format!("{theme}:{part}");
    let child = sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD_ENV, mode.as_str())])?;
    let mut running = Running::new(child)?;
    running
        .line_where(STARTUP, |line| line == "ready")
        .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
    let file = format!("notification-settings-{name}.png");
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

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The made-up account: Teams' default settings, and b and d followed.
fn seed(core: &FakeCore) {
    for (mri, contact, name) in [(LAB_B, "contact-b", "Ben Bright"), (LAB_D, "contact-d", "Dana Dale")] {
        locked(&core.status_follows).push(StatusFollow {
            mri: mri.to_owned(),
            contact: contact.to_owned(),
            email: None,
        });
        locked(&core.people).insert(
            mri.to_owned(),
            Person {
                mri: mri.to_owned(),
                name: Some(name.to_owned()),
                from: Some(NameFrom::Graph),
                picture: None,
                looking: false,
            },
        );
    }
    locked(&core.names).insert(LAB_A.to_owned(), "Ann Able".to_owned());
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

fn child(mode: &str) -> SandboxResult {
    fixture::window_allowed()?;
    let (theme, part) = mode.split_once(':').ok_or("bad child mode")?;
    let theme: &'static str = if theme == DARK_KEY { DARK_KEY } else { LIGHT_KEY };
    let part = part.to_owned();
    let application = fixture::application().with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = open(theme, part, cx) {
            eprintln!("failed to open the window: {error:#}");
            cx.quit();
        }
    });
    Ok(())
}

fn open(theme: &'static str, part: String, cx: &mut App) -> gpui::Result<()> {
    let core = Arc::new(FakeCore::default());
    seed(&core);
    let (events, received) = mpsc::unbounded_channel();
    let source = FakeEvents {
        events: received,
        shutdowns: Arc::new(AtomicUsize::new(0)),
    };
    let models = Models::new(cx);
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
    let window = teams_ui::window::open(cx, APP_ID, "Notifications and activity".into(), parts)?;
    let shell = teams_ui::window::content(window, cx)
        .and_then(|root| root.read(cx).shell_in(cx).cloned())
        .ok_or_else(|| io::Error::other("missing the window's shell"))?;
    let _ = events.send(Event::Presence {
        mri: LAB_A.to_owned(),
        availability: Availability::Available,
    });
    // the bridge and the event channel live as long as the app
    mem::forget((bridge, events));
    window.update(cx, |_, window, _| {
        after_frames(window, FRAMES, move |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_settings_page(Page::Notifications, window, cx);
            });
            after_frames(window, FRAMES, move |window, cx| {
                show(&shell, &part, cx);
                window.refresh();
                after_frames(window, FRAMES, |_, _| say("ready"));
            });
        });
    })?;
    Ok(())
}

/// Puts the page in `part`'s state.
fn show(shell: &Entity<Shell>, part: &str, cx: &mut App) {
    let view = shell.read(cx).settings_view().clone();
    match part.parse::<u16>() {
        Ok(step) => view.update(cx, |view, cx| {
            view.scroll_page_to(f32::from(step.saturating_sub(1)) * STEP);
            cx.notify();
        }),
        Err(_) => view.update(cx, SettingsView::open_status_page),
    }
}
