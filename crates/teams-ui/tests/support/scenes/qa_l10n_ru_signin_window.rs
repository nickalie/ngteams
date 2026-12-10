//! The first sign-in screen (`teams_ui::account_prompt`) with the app language set to Russian, drawn in the private UI
//! sandbox in light and dark: the Microsoft 365 form with its problem, the sign-in under way, the own server's form
//! with its problem, and an own server's account asked for its password again. The child checks that each text the
//! screen shows has a Russian row; the parent keeps each window as `target/ui-shots/qa-l10n-ru-signin-*.png`. All
//! values are made up and nothing leaves the process.

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use gpui::{App, Entity, Window, WindowAppearance};
use teams_ui::account_prompt::{self, AccountPrompt, OwnOffer, SignInKind};
use teams_ui::l10n::{Choice, Language, tr};
#[path = "../window_fixture.rs"]
mod fixture;
use fixture::{Running, Sandbox, SandboxResult, sandbox_or_skip};

/// Which mode the child runs in: `<light|dark>:<part>`.
const CHILD: &str = "TEAMS_UI_QA_L10N_RU_SIGNIN_WINDOW";
const APP_ID: &str = "ngteams-qa-l10n-ru-signin-test";
const PARTS: [&str; 4] = ["microsoft", "signing-in", "own", "again"];
const SERVER: &str = "https://chat.example.test";
const USER: &str = "someone@example.test";
const STARTUP: Duration = Duration::from_secs(90);
const WAIT: Duration = Duration::from_secs(20);
const FRAMES: usize = 30;

pub(super) fn main() -> ExitCode {
    let outcome = match std::env::var(CHILD) {
        Ok(mode) => child(&mode),
        Err(_) => parent(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa l10n ru sign-in window: {error}");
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
    let Some(sandbox) = sandbox_or_skip("teams-ui qa l10n ru sign-in window")? else {
        return Ok(());
    };
    for theme in ["light", "dark"] {
        for part in PARTS {
            shot(&sandbox, theme, part).map_err(|error| format!("{theme} {part}: {error}{}", sandbox.logs()))?;
        }
    }
    say("teams-ui qa l10n ru sign-in window: ok");
    Ok(())
}

fn shot(sandbox: &Sandbox, theme: &str, part: &str) -> SandboxResult {
    let mode = format!("{theme}:{part}");
    let child = sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD, mode.as_str())])?;
    let mut running = Running::new(child)?;
    let line = running
        .line_where(STARTUP, |line| line == "ready" || line.starts_with("not russian:"))
        .map_err(|error| running.fail(&format!("no ready line: {error:?}")))?;
    let file = format!("qa-l10n-ru-signin-{theme}-{part}.png");
    let png = sandbox.screenshot(&file, false)?;
    let kept = shots_dir()?.join(&file);
    fs::copy(&png, &kept)?;
    say(&format!("shot {}", kept.display()));
    sandbox.close_window()?;
    let (status, stderr) = running.finish(WAIT)?;
    if line != "ready" {
        return Err(format!("{line} (see {})", kept.display()).into());
    }
    if !status.success() {
        return Err(format!("the child exited {status}: {stderr}").into());
    }
    Ok(())
}

// --- the child: the sign-in window in Russian ---

fn child(mode: &str) -> SandboxResult {
    fixture::window_allowed()?;
    let (theme, part) = mode.split_once(':').ok_or("bad child mode")?;
    let dark = theme == "dark";
    let part = part.to_owned();
    teams_ui::l10n::start(Choice::Fixed(Language::Russian));
    let application = fixture::application().with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = open(dark, &part, cx) {
            eprintln!("failed to open the window: {error:#}");
            cx.quit();
        }
    });
    Ok(())
}

fn open(dark: bool, part: &str, cx: &mut App) -> gpui::Result<()> {
    let (account, own) = match part {
        "signing-in" => (Some(USER), OwnOffer::Choice),
        "again" => (
            None,
            OwnOffer::Again {
                server: SERVER.to_owned(),
                user: USER.to_owned(),
            },
        ),
        _ => (None, OwnOffer::Choice),
    };
    let (window, prompt) = account_prompt::open_offering(cx, APP_ID, "ngteams".into(), account, &own)?;
    let part = part.to_owned();
    window.update(cx, |_, window, _| {
        after_frames(window, FRAMES, move |window, cx| {
            // after the window reported the sandbox's light appearance, which would replace it
            if dark {
                teams_ui::theme::apply(WindowAppearance::Dark, cx);
            }
            show(&prompt, &part, window, cx);
            window.refresh();
            after_frames(window, FRAMES, move |_, cx| say(&verdict(&prompt, cx)));
        });
    })?;
    Ok(())
}

/// Puts the screen in `part`'s state.
fn show(prompt: &Entity<AccountPrompt>, part: &str, window: &mut Window, cx: &mut App) {
    prompt.update(cx, |prompt, cx| match part {
        "microsoft" | "signing-in" => prompt.submit(cx),
        "own" => {
            prompt.choose(SignInKind::OwnServer, window, cx);
            prompt.submit(cx);
        }
        _ => {}
    });
}

/// `ready` when the screen's question and problem have Russian rows, else what has none.
fn verdict(prompt: &Entity<AccountPrompt>, cx: &App) -> String {
    let prompt = prompt.read(cx);
    let mut english: Vec<String> = Vec::new();
    if tr(prompt.asks()) == prompt.asks() {
        english.push(prompt.asks().to_owned());
    }
    if let Some(problem) = prompt.problem()
        && tr(problem) == problem.as_ref()
    {
        english.push(problem.to_string());
    }
    if teams_ui::l10n::current() != Language::Russian {
        english.push("the app language".to_owned());
    }
    if english.is_empty() {
        "ready".to_owned()
    } else {
        format!("not russian: {}", english.join(" | "))
    }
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
