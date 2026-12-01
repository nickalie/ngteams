//! A message's right-click menu in the main window, in the private UI sandbox, as a user opens it: the sandbox's
//! pointer right-clicks someone else's message and the account's own, a click on the menu's first quick reaction
//! reacts, Escape closes the menu, and the keys move to "Copy text" and pick it, which puts the text on the sandbox's
//! clipboard (read over Wayland by another client). Each menu is screenshotted in Teams Light and Teams Dark to
//! `target/ui-shots/message-menu-{other,own}-{light,dark}.png`. Over the fake engine with made-up names and text;
//! never reaches a tenant.
//!
//! The child finds a spot on each message's bubble where a right click opens its menu and says it. Then it says each
//! time the menu opens or closes, and each reaction. The parent drives the pointer and the keys and asks for the dark
//! theme through a file in the child's directory.

#[expect(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "shared synthetic view-test engine, no live requests"
)]
#[path = "../../common/mod.rs"]
mod common;

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{Arc, PoisonError, atomic::AtomicUsize},
    time::Duration,
};

use common::{FakeCore, FakeEvents, LAB_A, LAB_B};
use gpui::{App, AppContext as _, AsyncApp, Entity, Window, WindowingModes};
use teams_core::Action;
use teams_store::{Conversation, ConversationKind, Member, Message};
use teams_ui::{
    Bridge, Core, Models, ViewTrace,
    chat_view::ChatView,
    settings::{Settings, SettingsModel},
    shell::{Shell, ShellParts},
};
use tokio::sync::mpsc;
use ui_sandbox::{
    NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, input::keys, sandbox_or_skip, wait_until,
};

const CHILD: &str = "TEAMS_UI_MESSAGE_MENU_WINDOW";
/// The directory where the parent asks for the dark theme (a file named [`DARK`]).
const DIR: &str = "TEAMS_UI_MESSAGE_MENU_DIR";
const DARK: &str = "dark";
const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
const AT: i64 = 1_767_268_800_000;
const MINUTE: i64 = 60_000;
const WAIT: Duration = Duration::from_secs(90);
const STEP: Duration = Duration::from_millis(150);
const OTHER: &str = "other";
const OWN: &str = "own";
const OWN_TEXT: &str = "Mine: the made-up plan is ready";
/// From the menu's top left corner to the middle of its first quick reaction: its border and padding, then half the
/// button.
const FIRST_REACTION: f32 = 21.0;

fn say(text: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

pub(super) fn main() -> ExitCode {
    let result = match std::env::var(CHILD) {
        Ok(_) => child(),
        Err(_) => parent(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("message menu window: {error}");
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
    let options = SandboxOptions {
        niri_extra: NIRI_FULL_WINDOW,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("message menu", &options)? else {
        return Ok(());
    };
    let dir = tempfile::tempdir()?;
    walk(&sandbox, dir.path()).map_err(|error| format!("{error}\n{}", sandbox.logs()).into())
}

/// A spot the child found, in output pixels.
type Spot = (u32, u32);

fn spot(line: &str) -> SandboxResult<Spot> {
    let mut words = line.split_whitespace().skip(2);
    let mut number = || -> SandboxResult<u32> {
        let word = words.next().ok_or("a spot has two numbers")?;
        Ok(word.parse::<u32>()?)
    };
    Ok((number()?, number()?))
}

fn walk(sandbox: &Sandbox, dir: &Path) -> SandboxResult {
    let dir_text = dir.to_string_lossy().into_owned();
    let mut running =
        Running::new(sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD, "1"), (DIR, &dir_text)])?)?;
    let other = running
        .line_where(WAIT, |line| line.starts_with("at other "))
        .map_err(|error| running.fail(&format!("no spot on someone else's message: {error:?}")))?;
    let own = running
        .line_where(WAIT, |line| line.starts_with("at own "))
        .map_err(|error| running.fail(&format!("no spot on the account's own message: {error:?}")))?;
    let (other, own) = (spot(&other)?, spot(&own)?);
    let mut walk = Walk { sandbox, running };

    // someone else's message: the menu at the pointer, its first quick reaction clicked
    let first = walk.open(other, OTHER)?;
    walk.shot("message-menu-other-light.png")?;
    walk.sandbox.input()?.click(first.0, first.1, keys::BTN_LEFT)?;
    walk.expect_all(&["reacted other like", "closed"])?;

    // the account's own: Escape closes it
    walk.open(own, OWN)?;
    walk.shot("message-menu-own-light.png")?;
    walk.key(keys::ESC)?;
    walk.expect("closed")?;

    fs::write(dir.join(DARK), "")?;
    walk.expect("theme dark")?;
    walk.open(other, OTHER)?;
    walk.shot("message-menu-other-dark.png")?;
    walk.key(keys::ESC)?;
    walk.expect("closed")?;

    // the keys: Down through the five reactions, Reply and Edit to Copy text, then Enter
    walk.open(own, OWN)?;
    walk.shot("message-menu-own-dark.png")?;
    for _ in 0..8 {
        walk.key(keys::DOWN)?;
    }
    walk.key(keys::ENTER)?;
    walk.expect("closed")?;
    let copied = wait_until(Duration::from_secs(10), || {
        let offers = walk.sandbox.read_clipboard().ok()?;
        offers
            .into_iter()
            .find(|(kind, _)| kind.starts_with("text/plain"))
            .map(|(_, bytes)| String::from_utf8_lossy(&bytes).into_owned())
    });
    if copied.as_deref() != Some(OWN_TEXT) {
        return Err(walk.running.fail(&format!("Copy text put {copied:?} on the clipboard")));
    }
    say("message menu: ok");
    walk.sandbox.niri_msg(&["action", "close-window"])?;
    let (status, stderr) = walk.running.finish(Duration::from_secs(20))?;
    if !status.success() {
        return Err(format!("child {status}: {stderr}").into());
    }
    Ok(())
}

struct Walk<'s> {
    sandbox: &'s Sandbox,
    running: Running,
}

impl Walk<'_> {
    fn expect(&mut self, wanted: &str) -> SandboxResult {
        self.running
            .line_where(WAIT, |line| line == wanted)
            .map(|_| ())
            .map_err(|error| self.running.fail(&format!("no {wanted:?}: {error:?}")))
    }

    /// Each of `wanted`, in any order.
    fn expect_all(&mut self, wanted: &[&str]) -> SandboxResult {
        let mut left: Vec<&str> = wanted.to_vec();
        while !left.is_empty() {
            let line = self
                .running
                .line_where(WAIT, |line| left.contains(&line))
                .map_err(|error| self.running.fail(&format!("no {left:?}: {error:?}")))?;
            left.retain(|wanted| *wanted != line);
        }
        Ok(())
    }

    /// A right click with the sandbox's pointer at `at`: the menu of message `which` opens. Where its first quick
    /// reaction is.
    fn open(&mut self, at: Spot, which: &str) -> SandboxResult<Spot> {
        self.sandbox.input()?.click(at.0, at.1, keys::BTN_RIGHT)?;
        let prefix = format!("menu {which} ");
        let line = self
            .running
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| self.running.fail(&format!("no {prefix:?}: {error:?}")))?;
        std::thread::sleep(STEP);
        spot(&line)
    }

    fn key(&mut self, key: u32) -> SandboxResult {
        self.sandbox.input()?.key(key)?;
        std::thread::sleep(STEP);
        Ok(())
    }

    fn shot(&mut self, name: &str) -> SandboxResult {
        let png = self.sandbox.screenshot(name, true)?;
        let kept = shots()?.join(name);
        fs::copy(png, &kept)?;
        say(&format!("shot {}", kept.display()));
        Ok(())
    }
}

fn message(id: i64, sender: &str, name: &str, content: &str) -> Message {
    Message {
        conversation_id: AB.to_owned(),
        id: id.to_string(),
        version: 1,
        client_message_id: None,
        sender: Some(sender.to_owned()),
        sender_name: Some(name.to_owned()),
        message_type: "RichText/Html".to_owned(),
        content: content.to_owned(),
        properties: None,
        arrival_time: id,
        compose_time: Some(id),
        edit_time: None,
        delete_time: None,
    }
}

fn seed(core: &FakeCore) {
    core.conversations
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Conversation {
            id: AB.to_owned(),
            kind: ConversationKind::OneToOne,
            topic: None,
            version: 1,
            last_activity: Some(AT + MINUTE),
        });
    core.messages.lock().unwrap_or_else(PoisonError::into_inner).insert(
        AB.to_owned(),
        vec![
            message(
                AT,
                LAB_B,
                "Lab Bee",
                "<p>Theirs: a made-up question about the launch</p>",
            ),
            message(AT + MINUTE, LAB_A, "Lab Ay", &format!("<p>{OWN_TEXT}</p>")),
        ],
    );
    core.members.lock().unwrap_or_else(PoisonError::into_inner).insert(
        AB.to_owned(),
        [LAB_A, LAB_B].iter().map(|mri| Member::new(mri, None)).collect(),
    );
    let mut names = core.names.lock().unwrap_or_else(PoisonError::into_inner);
    names.insert(LAB_A.to_owned(), "Lab Ay".to_owned());
    names.insert(LAB_B.to_owned(), "Lab Bee".to_owned());
}

fn child() -> SandboxResult {
    ui_sandbox::window_allowed()?;
    let application = gpui_platform::linux(WindowingModes::WAYLAND).with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = open(cx) {
            eprintln!("message menu open: {error}");
            cx.quit();
        }
    });
    Ok(())
}

fn after_frames(window: &mut Window, n: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        if n <= 1 {
            done(window, cx);
        } else {
            after_frames(window, n - 1, done);
            window.refresh();
        }
    });
    window.refresh();
}

fn open(cx: &mut App) -> gpui::Result<()> {
    let core = Arc::new(FakeCore::default());
    seed(&core);
    let (events, received) = mpsc::unbounded_channel();
    let models = Models::new(cx);
    let source = FakeEvents {
        events: received,
        shutdowns: Arc::new(AtomicUsize::new(0)),
    };
    let shared: Arc<dyn Core> = core.clone();
    let bridge = cx.new(|cx| Bridge::start(source, shared, models.clone(), cx));
    let parts = ShellParts {
        core: bridge.read(cx).core(),
        models,
        settings: cx.new(|_| SettingsModel::in_memory(Settings::default())),
        trace: Arc::new(ViewTrace::off()),
    };
    let window = teams_ui::window::open(cx, "ngteams-message-menu-test", "Message menu".into(), parts)?;
    let root = teams_ui::window::content(window, cx).ok_or_else(|| io::Error::other("missing shell"))?;
    let shell = root
        .read(cx)
        .shell_in(cx)
        .cloned()
        .ok_or_else(|| io::Error::other("missing shell"))?;
    window.update(cx, |_, window, _| {
        after_frames(window, 30, move |window, cx| {
            shell.update(cx, |shell, cx| shell.open_chat(AB.to_owned(), window, cx));
            after_frames(window, 30, move |window, cx| {
                if find_spots(&shell, window, cx) {
                    let handle = window.window_handle();
                    cx.spawn(async move |cx| watch(handle, shell, core, cx).await).detach();
                } else {
                    cx.quit();
                }
            });
        });
    })?;
    std::mem::forget((bridge, events));
    Ok(())
}

/// A right click at `at` in the window, as the platform gives it.
fn right_click(window: &mut Window, cx: &mut App, at: gpui::Point<gpui::Pixels>) {
    let events = [
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: at,
            button: gpui::MouseButton::Right,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }),
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position: at,
            button: gpui::MouseButton::Right,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
        }),
    ];
    for event in events {
        window.dispatch_event(event, cx);
    }
}

/// Says a spot on each message where a right click opens its menu: someone else's near its bubble's left edge, the
/// account's own near its right edge (where the menu opens on the pointer's left). Whether both were found.
fn find_spots(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) -> bool {
    let Some(chat) = shell.read(cx).chat().cloned() else {
        return false;
    };
    let Some(area) = chat.read(cx).messages_area().get() else {
        return false;
    };
    let scale = window.scale_factor();
    let step = gpui::px(4.0);
    let rows: Vec<gpui::Pixels> = (0..400u16)
        .map(|row| area.origin.y + step * f32::from(row))
        .take_while(|y| *y < area.bottom())
        .collect();
    let columns = |from_right: bool| -> Vec<gpui::Pixels> {
        (0..120u16)
            .map(|column| {
                let along = step * f32::from(column);
                if from_right {
                    area.right() - gpui::px(24.0) - along
                } else {
                    area.origin.x + gpui::px(40.0) + along
                }
            })
            .collect()
    };
    let mut found = 0;
    for (which, id, from_right) in [(OTHER, AT, false), (OWN, AT + MINUTE, true)] {
        let id = id.to_string();
        let hit = rows.iter().find_map(|y| {
            columns(from_right).into_iter().find_map(|x| {
                let at = gpui::point(x, *y);
                right_click(window, cx, at);
                let opened = chat.read(cx).options() == Some(id.as_str());
                chat.update(cx, ChatView::close_message_menu);
                opened.then_some(at)
            })
        });
        if let Some(at) = hit {
            say(&format!(
                "at {which} {:.0} {:.0}",
                f32::from(at.x) * scale,
                f32::from(at.y) * scale
            ));
            found += 1;
        } else {
            eprintln!("no spot on {which} in {area:?}");
        }
    }
    found == 2
}

/// Says each time the menu opens or closes and each reaction; switches to the dark theme when the parent asks.
async fn watch(handle: gpui::AnyWindowHandle, shell: Entity<Shell>, core: Arc<FakeCore>, cx: &mut AsyncApp) {
    let dark = std::env::var_os(DIR).map(|dir| PathBuf::from(dir).join(DARK));
    let mut was: Option<String> = None;
    let mut reactions = 0;
    let mut dark_done = false;
    loop {
        cx.background_executor().timer(Duration::from_millis(50)).await;
        let (now, drawn, scale) = cx.update(|cx| {
            let scale = handle.update(cx, |_, window, _| window.scale_factor()).unwrap_or(1.0);
            let chat = shell.read(cx).chat().map(|chat: &Entity<ChatView>| chat.read(cx));
            (
                chat.and_then(|chat| chat.options().map(str::to_owned)),
                chat.and_then(ChatView::message_menu_bounds),
                scale,
            )
        });
        if now != was {
            match (&now, drawn) {
                (Some(id), Some(menu)) => {
                    let which = if *id == AT.to_string() { OTHER } else { OWN };
                    let first = menu.origin + gpui::point(gpui::px(FIRST_REACTION), gpui::px(FIRST_REACTION));
                    say(&format!(
                        "menu {which} {:.0} {:.0}",
                        f32::from(first.x) * scale,
                        f32::from(first.y) * scale
                    ));
                }
                // drawn on a later frame
                (Some(_), None) => continue,
                (None, _) => say("closed"),
            }
            was = now;
        }
        let actions = core.actions.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let reacted: Vec<(String, String)> = actions
            .into_iter()
            .filter_map(|action| match action {
                Action::React { message_id, key, .. } => Some((message_id, key)),
                _ => None,
            })
            .collect();
        for (message, key) in reacted.iter().skip(reactions) {
            let which = if *message == AT.to_string() { OTHER } else { OWN };
            say(&format!("reacted {which} {key}"));
        }
        reactions = reacted.len();
        if !dark_done && dark.as_ref().is_some_and(|file| file.exists()) {
            dark_done = true;
            let _ = handle.update(cx, |_, _, cx| teams_ui::theme::apply(gpui::WindowAppearance::Dark, cx));
            say("theme dark");
        }
    }
}
