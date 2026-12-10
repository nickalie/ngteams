//! QA of task 1400, in the UI sandbox: the "Language" group of the General page and the settings file of the app,
//! across a restart (`harness = false`: GPUI runs on the process's main thread).
//!
//! The child is the app's desktop window over the fake engine, with the app's own settings model over a settings
//! file in a temporary directory (`ngteams::app::settings`). The parent clicks the switch and the list where a user
//! sees them, and asks the child, through a file in the sandbox dir, which language the app shows and what the
//! settings and the file hold.
//!
//! - **A file of an earlier release** (synthetic, [`OLD_FILE`]) has no `language` key. It loads with no problem, the
//!   switch is on, and the start does not write the file. A click on the list then changes nothing.
//! - **The switch off** keeps the language shown (a test build shows English with the switch on) and writes it. The
//!   save keeps every value of the old file but its retired keys.
//! - **The list** applies a language at once and writes it.
//! - **A restart** shows the saved language from the start. The switch on again follows the system (English in a
//!   test build) and writes `system`.
//!
//! `QA1400_EVIDENCE` names a directory that gets the screenshots, the files and the states. Screenshots also go to
//! `target/ui-shots/qa1400-*.png`. Every value is made up.
//!
//! Without weston 15, niri or `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

#[expect(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "the shared fake engine of the view tests (test code, which unwraps): its test-context rig and trace \
              capture serve them, not a window; this binary runs without the test harness, so not as `cfg(test)`"
)]
#[path = "../../../../teams-ui/tests/common/mod.rs"]
mod common;

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};
use std::{fs, mem, thread};

use common::{FakeCore, FakeEvents};
use gpui::{App, AppContext as _, AsyncApp, Entity, Window, WindowHandle, WindowingModes};
use serde_json::{Value, json};
use teams_ui::desktop::{Desktop, DesktopParts};
use teams_ui::settings::SettingsFile;
use teams_ui::settings_view::Page;
use teams_ui::shell::Shell;
use teams_ui::view::Root;
use teams_ui::window::KitRoot;
use teams_ui::{Bridge, Models, ShellParts, ViewTrace};
use tokio::sync::mpsc;
use ui_sandbox::input::keys;
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip};

/// The child's settings directory; the parent runs without it.
const CHILD_ENV: &str = "QA1400_CHILD";
const EVIDENCE_ENV: &str = "QA1400_EVIDENCE";
/// The file in the sandbox dir the parent writes a question to (`<n> <verb>`); the child answers `re <n> <answer>`.
const ASK: &str = "qa1400-ask";
const APP_ID: &str = "ngteams-qa-language";
const FILE: &str = "settings.toml";
const STARTUP: Duration = Duration::from_secs(120);
const WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(100);
const SETTLE: Duration = Duration::from_millis(700);
const READY_FRAMES: usize = 30;

/// The column through the right-aligned switches of the General page, and a column each side of them that only the
/// lists and the "On"/"Off" labels reach.
const SWITCH_X: u32 = 1137;
const SWITCH_SIDES: [u32; 2] = [1112, 1158];
/// A switch's height in pixels, with some margin.
const SWITCH_HEIGHT: std::ops::RangeInclusive<u32> = 12..=30;
/// The "App language" list.
const LANGUAGE_LIST: (u32, u32) = (1042, 674);
/// The list's "Русский" row, with the list open.
const RUSSIAN_ROW: (u32, u32) = (980, 752);

/// A settings file with no `language` key, as releases before the language setting wrote it, and a value other than
/// the default for some settings. `first_run` and `ai_features` keep the first-run dialogs away.
const OLD_FILE: &str = r#"send_typing = false
first_run = "confirmed"
ai_features = false
notifications = "mentions"
idle_minutes = 15
manual_status = "do-not-disturb"
follow_system_theme = false
theme = "teams-light"
time_format = "24-hour"
message_translate_to = "German"
"#;

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD_ENV) {
        Ok(dir) => child(PathBuf::from(dir)),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_language_settings_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn ensure(holds: bool, what: impl FnOnce() -> String) -> SandboxResult {
    if holds { Ok(()) } else { Err(what().into()) }
}

fn shots_dir() -> io::Result<PathBuf> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .map_or_else(|| PathBuf::from("target"), Path::to_owned)
        .join("ui-shots");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

// --- the parent: the user's eyes and hands ---

/// One run of the app over a settings directory.
struct Run<'a> {
    sandbox: &'a Sandbox,
    running: Option<Running>,
    asked: u32,
    evidence: Option<PathBuf>,
}

impl<'a> Run<'a> {
    fn start(sandbox: &'a Sandbox, dir: &Path, evidence: Option<&Path>) -> SandboxResult<Self> {
        // A killed run can leave a question that the next child answers before it is ready.
        let _ = fs::remove_file(sandbox.path(ASK));
        let _ = fs::remove_file(sandbox.path(&format!("{ASK}.staged")));
        let child = sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD_ENV, &dir.to_string_lossy())])?;
        let mut running = Running::new(child)?;
        running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
        Ok(Self {
            sandbox,
            running: Some(running),
            asked: 0,
            evidence: evidence.map(Path::to_owned),
        })
    }

    fn running(&mut self) -> SandboxResult<&mut Running> {
        self.running.as_mut().ok_or_else(|| "the app is not running".into())
    }

    fn ask(&mut self, verb: &str) -> SandboxResult<String> {
        self.asked += 1;
        let staged = self.sandbox.path(&format!("{ASK}.staged"));
        fs::write(&staged, format!("{} {verb}", self.asked))?;
        fs::rename(&staged, self.sandbox.path(ASK))?;
        let prefix = format!("re {} ", self.asked);
        let line = self
            .running()?
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| format!("no answer to {verb}: {error:?}"))?;
        Ok(line[prefix.len()..].to_owned())
    }

    fn state(&mut self) -> SandboxResult<Value> {
        Ok(serde_json::from_str(&self.ask("state")?)?)
    }

    fn until(&mut self, what: &str, wanted: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        let start = Instant::now();
        loop {
            let state = self.state()?;
            if wanted(&state) {
                return Ok(state);
            }
            if start.elapsed() > WAIT {
                let last = json!({"shown": state["shown"], "problems": state["problems"], "file": state["file"]});
                return Err(format!("{what}: never came; last {last}").into());
            }
            thread::sleep(POLL);
        }
    }

    fn click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.sandbox.input()?.click(x, y, keys::BTN_LEFT)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.sandbox.input()?.move_to(5, 790)?;
        thread::sleep(SETTLE);
        let file = format!("qa1400-{name}.png");
        let png = self.sandbox.screenshot(&file, false)?;
        fs::copy(&png, shots_dir()?.join(&file))?;
        if let Some(dir) = &self.evidence {
            fs::copy(&png, dir.join(&file))?;
        }
        Ok(png)
    }

    /// Takes the shot `name` of the General page and finds the "Follow the system language" switch in it. A fixed
    /// point misses it: a Russian note wraps to more lines and moves the switch down.
    fn follow_switch(&mut self, name: &str) -> SandboxResult<(u32, u32)> {
        let shot = image::open(self.shot(name)?)?.to_rgb8();
        let switches = switches(&shot);
        say(&format!("  switches of {name} at {switches:?}"));
        follow_switch_of(&switches).ok_or_else(|| format!("no language switch in {name}: {switches:?}").into())
    }

    fn keep(&self, name: &str, text: &str) -> SandboxResult {
        if let Some(dir) = &self.evidence {
            fs::write(dir.join(name), text)?;
        }
        Ok(())
    }

    fn quit(mut self) -> SandboxResult {
        let _ = self.ask("quit")?;
        let running = self.running.take().ok_or("the app is not running")?;
        let (status, stderr) = running.finish(WAIT)?;
        ensure(status.success(), || format!("the app exited {status}: {stderr}"))
    }
}

/// The vertical middles of the switches in `shot`, from the top: the runs of rows that are drawn in [`SWITCH_X`] but
/// not in [`SWITCH_SIDES`], as high as a switch. A list or a segmented control also reaches the sides.
fn switches(shot: &image::RgbImage) -> Vec<u32> {
    let drawn = |x: u32, y: u32| shot.get_pixel(x, y).0 != [255, 255, 255];
    let in_switch = |y: u32| drawn(SWITCH_X, y) && !SWITCH_SIDES.iter().any(|&x| drawn(x, y));
    let mut found = Vec::new();
    let mut start = None;
    for y in 0..=shot.height() {
        match (start, y < shot.height() && in_switch(y)) {
            (None, true) => start = Some(y),
            (Some(top), false) => {
                if SWITCH_HEIGHT.contains(&(y - top)) {
                    found.push(top + (y - top) / 2);
                }
                start = None;
            }
            _ => {}
        }
    }
    found
}

/// The "Follow the system language" switch: the second switch of the General page, after "Report my availability".
fn follow_switch_of(switches: &[u32]) -> Option<(u32, u32)> {
    switches.get(1).map(|&y| (SWITCH_X, y))
}

fn text(state: &Value, key: &str) -> String {
    state[key].as_str().unwrap_or_default().to_owned()
}

fn has_line(state: &Value, line: &str) -> bool {
    text(state, "file").lines().any(|kept| kept == line)
}

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        niri_extra: NIRI_FULL_WINDOW,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa1400 language settings window", &options)? else {
        return Ok(());
    };
    let evidence = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from);
    if let Some(dir) = &evidence {
        fs::create_dir_all(dir)?;
    }
    let home = tempfile::tempdir()?;
    let dir = home.path().join("old");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(FILE), OLD_FILE)?;
    let outcome = old_file_switch_and_list(&sandbox, &dir, evidence.as_deref())
        .inspect(|()| say("check old file, switch and list: ok"))
        .and_then(|()| restart(&sandbox, &dir, evidence.as_deref()))
        .inspect(|()| say("check restart: ok"));
    match outcome {
        Ok(()) => {
            say("qa1400 language settings window: ok");
            Ok(())
        }
        Err(error) => Err(format!("{error}{}", sandbox.logs()).into()),
    }
}

fn old_file_switch_and_list(sandbox: &Sandbox, dir: &Path, evidence: Option<&Path>) -> SandboxResult {
    let mut run = Run::start(sandbox, dir, evidence)?;
    let loaded = run.state()?;
    run.keep("old-loaded-state.json", &serde_json::to_string_pretty(&loaded)?)?;
    ensure(loaded["problems"] == json!([]), || {
        format!("problems: {}", loaded["problems"])
    })?;
    ensure(text(&loaded, "language") == "System", || {
        format!("an old file gave {}", loaded["language"])
    })?;
    ensure(text(&loaded, "shown") == "en", || format!("shown {}", loaded["shown"]))?;
    ensure(text(&loaded, "file") == OLD_FILE, || {
        "the start wrote the file".to_owned()
    })?;
    let _ = run.ask("page general")?;
    let follow_switch = run.follow_switch("old-general")?;
    run.click(LANGUAGE_LIST)?;
    run.shot("old-list-with-switch-on")?;
    let unchanged = run.state()?;
    ensure(text(&unchanged, "file") == OLD_FILE, || {
        "a click on the list with the switch on wrote the file".to_owned()
    })?;
    run.click(follow_switch)?;
    let off = run.until("the switch off saved", |state| has_line(state, "language = \"en\""))?;
    ensure(text(&off, "shown") == "en", || {
        format!("the switch off shows {}", off["shown"])
    })?;
    run.keep("saved-switch-off.toml", &text(&off, "file"))?;
    run.shot("switch-off")?;
    kept_the_old_file(&loaded, &off)?;
    run.click(LANGUAGE_LIST)?;
    run.shot("list-open")?;
    run.click(RUSSIAN_ROW)?;
    let russian = run.until("Russian applied and saved", |state| {
        text(state, "shown") == "ru" && has_line(state, "language = \"ru\"")
    })?;
    run.keep("saved-russian.toml", &text(&russian, "file"))?;
    run.shot("russian")?;
    run.quit()
}

/// A save after the old file keeps each value of it but the retired keys (`teams_app::settings::keys::RETIRED`), and
/// adds `language`. The save also writes each other setting at its value.
fn kept_the_old_file(loaded: &Value, saved: &Value) -> SandboxResult {
    let old: toml::Table = OLD_FILE.parse()?;
    let new: toml::Table = text(saved, "file").parse()?;
    let changed: Vec<&String> = old
        .iter()
        .filter(|(key, _)| !teams_app::settings::keys::RETIRED.contains(&key.as_str()))
        .filter(|(key, value)| new.get(key.as_str()) != Some(value))
        .map(|(key, _)| key)
        .collect();
    ensure(changed.is_empty(), || format!("the save changed or lost {changed:?}"))?;
    ensure(new.get("language").and_then(toml::Value::as_str) == Some("en"), || {
        format!("the save wrote language {:?}", new.get("language"))
    })?;
    let expected = text(loaded, "settings").replace("language: System", "language: Fixed(\n        English,\n    )");
    ensure(text(saved, "settings") == expected, || {
        format!(
            "a value other than the language changed:\n{}\n---\n{}",
            text(loaded, "settings"),
            text(saved, "settings")
        )
    })
}

fn restart(sandbox: &Sandbox, dir: &Path, evidence: Option<&Path>) -> SandboxResult {
    let saved = fs::read_to_string(dir.join(FILE))?;
    let mut run = Run::start(sandbox, dir, evidence)?;
    let state = run.state()?;
    ensure(text(&state, "shown") == "ru", || {
        format!("restart shows {}", state["shown"])
    })?;
    ensure(text(&state, "file") == saved, || "the start wrote the file".to_owned())?;
    let _ = run.ask("page general")?;
    let follow_switch = run.follow_switch("restart-russian")?;
    run.click(follow_switch)?;
    let following = run.until("the switch on again saved", |state| {
        has_line(state, "language = \"system\"")
    })?;
    ensure(text(&following, "shown") == "en", || {
        format!("the switch on shows {} in a test build", following["shown"])
    })?;
    run.keep("saved-follow-again.toml", &text(&following, "file"))?;
    run.shot("follow-again")?;
    run.quit()
}

// --- the child: the app's window over its settings file ---

fn child(dir: PathBuf) -> SandboxResult {
    ui_sandbox::window_allowed()?;
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| match open(&dir, cx) {
        Ok((window, desktop)) => answer(window, desktop, dir.join(FILE), cx),
        Err(error) => {
            eprintln!("failed to open the window: {error:#}");
            cx.quit();
        }
    });
    Ok(())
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

fn open(dir: &Path, cx: &mut App) -> gpui::Result<(WindowHandle<KitRoot>, Entity<Desktop>)> {
    let core: Arc<dyn teams_ui::Core> = Arc::new(FakeCore::default());
    let (events, received) = mpsc::unbounded_channel();
    let source = FakeEvents {
        events: received,
        shutdowns: Arc::new(AtomicUsize::new(0)),
    };
    let models = Models::new(cx);
    let drained = models.clone();
    let bridge = cx.new(|cx| Bridge::start(source, core, drained, cx));
    let settings = ngteams::app::settings(SettingsFile::new(dir.join(FILE)), None);
    // as `main` does before any window opens
    teams_ui::l10n::start(settings.settings().language);
    let shell = ShellParts {
        core: bridge.read(cx).core(),
        models,
        settings: cx.new(|_| settings),
        trace: Arc::new(ViewTrace::off()),
    };
    let desktop = cx.new(|cx| {
        Desktop::new(
            DesktopParts {
                app_id: APP_ID,
                app_name: "Teams (QA)".into(),
                title: "Teams (QA)".into(),
                shell,
                account_name: "Lab A".into(),
                account_detail: "synthetic account".into(),
                account_server: None,
                can_add: false,
                ringer: None,
                pictures_dir: None,
            },
            cx,
        )
    });
    let window = desktop.update(cx, Desktop::open_window)?;
    mem::forget((bridge, events));
    window.update(cx, |_, window, _| {
        after_frames(window, READY_FRAMES, |_, _| say("ready"));
    })?;
    Ok((window, desktop))
}

fn answer(window: WindowHandle<KitRoot>, desktop: Entity<Desktop>, file: PathBuf, cx: &mut App) {
    let Some(dir) = std::env::var_os(ui_sandbox::SANDBOX_ENV) else {
        say("no sandbox dir");
        return;
    };
    let ask = PathBuf::from(dir).join(ASK);
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(20)).await;
            let Ok(question) = fs::read_to_string(&ask) else {
                continue;
            };
            let _ = fs::remove_file(&ask);
            let (seq, verb) = question.split_once(' ').unwrap_or((question.as_str(), ""));
            if verb == "quit" {
                say(&format!("re {seq} ok"));
                cx.update(|cx| cx.quit());
                break;
            }
            let reply = window
                .update(cx, |kit, window, cx| on_window(kit, &desktop, &file, verb, window, cx))
                .unwrap_or_else(|_| "no window".to_owned());
            say(&format!("re {seq} {reply}"));
        }
    })
    .detach();
}

fn shell_of(kit: &KitRoot, cx: &App) -> Option<Entity<Shell>> {
    kit.view()
        .clone()
        .downcast::<Root>()
        .ok()?
        .read(cx)
        .shell_in(cx)
        .cloned()
}

fn on_window(
    kit: &KitRoot,
    desktop: &Entity<Desktop>,
    file: &Path,
    verb: &str,
    window: &mut Window,
    cx: &mut App,
) -> String {
    match verb {
        "state" => state_of(desktop, file, cx).to_string(),
        "page general" => {
            let Some(shell) = shell_of(kit, cx) else {
                return "no shell".to_owned();
            };
            shell.update(cx, |shell, cx| shell.open_settings_page(Page::General, window, cx));
            "ok".to_owned()
        }
        other => format!("unknown verb {other}"),
    }
}

fn state_of(desktop: &Entity<Desktop>, file: &Path, cx: &App) -> Value {
    let model = desktop.read(cx).settings().read(cx);
    json!({
        "shown": teams_ui::l10n::current().code(),
        "language": format!("{:?}", model.settings().language),
        "settings": format!("{:#?}", model.settings()),
        "problems": model.problems().iter().map(ToString::to_string).collect::<Vec<_>>(),
        "file": fs::read_to_string(file).ok(),
    })
}
