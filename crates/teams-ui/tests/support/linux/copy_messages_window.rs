//! A copy of several messages in the main window, in the private UI sandbox, as a user makes it: a drag from the
//! middle of one message to the middle of another, which takes the messages whole when the button goes up (as
//! Teams does), Ctrl+C on the sandbox's keyboard, and the sandbox's clipboard read over Wayland by another client
//! (data control), as a paste into another program reads it. The plain text holds each message whole after its
//! `[<time>] <name>` line (a reply's quote, the reactions too) and a line of one space, and the HTML keeps the link
//! and the marks. The selection is screenshotted to `target/ui-shots/copy-messages-selected.png`. Over the fake
//! engine with made-up names and text; never reaches a tenant.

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

use chrono::Local;
use common::{FakeCore, FakeEvents, LAB_A, LAB_B};
use gpui::{App, AppContext as _, Entity, Window, WindowingModes};
use teams_store::{Conversation, ConversationKind, Member, Message, Reaction};
use teams_ui::{
    Bridge, Core, Models, ViewTrace, clock, copy_time,
    settings::{Settings, SettingsModel},
    shell::{Shell, ShellParts},
};
use tokio::sync::mpsc;
use ui_sandbox::{
    NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, input::Modifier, sandbox_or_skip, wait_until,
};

const CHILD: &str = "TEAMS_UI_COPY_MESSAGES_WINDOW";
const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
const AT: i64 = 1_767_268_800_000;
const MINUTE: i64 = 60_000;
const WAIT: Duration = Duration::from_secs(90);
/// The evdev code of the C key.
const KEY_C: u32 = 46;
/// The rows of the messages area a press is tried on, 4 px apart.
const ROWS: u16 = 200;
const FIRST: &str = "Hello team, see the plan for the made-up launch";
const LAST: &str = "Last one from the made-up review";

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
            eprintln!("copy messages window: {error}");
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
    let Some(sandbox) = sandbox_or_skip("copy of several messages", &options)? else {
        return Ok(());
    };
    copy(&sandbox).map_err(|error| format!("{error}\n{}", sandbox.logs()).into())
}

fn copy(sandbox: &Sandbox) -> SandboxResult {
    let mut running = Running::new(sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD, "1")])?)?;
    let expected = running
        .line_where(WAIT, |line| line.starts_with("expect "))
        .map_err(|error| running.fail(&format!("no selection: {error:?}")))?;
    let expected: String = serde_json::from_str(expected.trim_start_matches("expect "))?;
    sandbox.input()?.key_with(&[Modifier::Ctrl], KEY_C)?;
    let read = || -> Option<(String, String)> {
        let offers = sandbox.read_clipboard().ok()?;
        let form = |kind: &str| {
            offers
                .iter()
                .find(|(offered, _)| offered == kind)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
        };
        Some((form("text/plain;charset=utf-8")?, form("text/html")?))
    };
    let (plain, html) = wait_until(Duration::from_secs(10), read).ok_or_else(|| {
        running.fail(&format!(
            "Ctrl+C put no text and HTML on the clipboard: {:?}",
            sandbox
                .read_clipboard()
                .map(|offers| offers.into_iter().map(|(kind, _)| kind).collect::<Vec<_>>())
        ))
    })?;
    // niri puts a screenshot on its clipboard, so it is taken once the copy was read
    let png = sandbox.screenshot("copy-messages-selected.png", true)?;
    let kept = shots()?.join("copy-messages-selected.png");
    fs::copy(png, &kept)?;
    say(&format!("shot {}", kept.display()));
    if plain != expected {
        return Err(format!("the plain text copied:\n{plain}\nnot:\n{expected}").into());
    }
    for wanted in [
        "<span data-teams=\"true\"><span><p>[",
        "&nbsp;</span><span><p>[",
        "<a href=\"https://example.com/plan\">the plan</a>",
        "<p><strong>Lab Bee</strong></p>",
        "<p>Thanks &amp; noted</p>",
        "<b>review</b>",
        "<p>like 2 heart 1</p>",
    ] {
        if !html.contains(wanted) {
            return Err(format!("the HTML copied lacks {wanted:?}: {html}").into());
        }
    }
    say("copy of several messages: ok");
    sandbox.niri_msg(&["action", "close-window"])?;
    let (status, stderr) = running.finish(Duration::from_secs(20))?;
    if !status.success() {
        return Err(format!("child {status}: {stderr}").into());
    }
    Ok(())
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

/// b's message with a link, a's reply quoting it, b's message with reactions.
fn messages() -> Vec<Message> {
    let reply = format!(
        "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{AT}\">\
         <strong itemprop=\"mri\" itemid=\"{LAB_B}\">Lab Bee</strong>\
         <span itemprop=\"time\" itemid=\"{AT}\"></span>\
         <p itemprop=\"preview\">Hello team</p></blockquote><p>Thanks &amp; noted</p>"
    );
    vec![
        message(
            AT,
            LAB_B,
            "Lab Bee",
            "<p>Hello team, see <a href=\"https://example.com/plan\">the plan</a> for the made-up launch</p>",
        ),
        message(AT + MINUTE, LAB_A, "Lab Ay", &reply),
        message(
            AT + 2 * MINUTE,
            LAB_B,
            "Lab Bee",
            "<p>Last one from the made-up <b>review</b></p>",
        ),
    ]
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
            last_activity: Some(AT + 2 * MINUTE),
        });
    core.messages
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(AB.to_owned(), messages());
    core.members.lock().unwrap_or_else(PoisonError::into_inner).insert(
        AB.to_owned(),
        [LAB_A, LAB_B].iter().map(|mri| Member::new(mri, None)).collect(),
    );
    let reaction = |key: &str, user: &str, at: i64| Reaction {
        key: key.to_owned(),
        user: user.to_owned(),
        time: at,
    };
    let last = (AT + 2 * MINUTE).to_string();
    core.reactions.lock().unwrap_or_else(PoisonError::into_inner).insert(
        last,
        vec![
            reaction("like", LAB_B, AT + 3 * MINUTE),
            reaction("heart", LAB_A, AT + 4 * MINUTE),
            reaction("like", LAB_A, AT + 5 * MINUTE),
        ],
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
            eprintln!("copy messages open: {error}");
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
    let shared: Arc<dyn Core> = core;
    let bridge = cx.new(|cx| Bridge::start(source, shared, models.clone(), cx));
    let parts = ShellParts {
        core: bridge.read(cx).core(),
        models,
        settings: cx.new(|_| SettingsModel::in_memory(Settings::default())),
        trace: Arc::new(ViewTrace::off()),
    };
    let window = teams_ui::window::open(cx, "ngteams-copy-messages-test", "Copy messages".into(), parts)?;
    let root = teams_ui::window::content(window, cx).ok_or_else(|| io::Error::other("missing shell"))?;
    let shell = root
        .read(cx)
        .shell_in(cx)
        .cloned()
        .ok_or_else(|| io::Error::other("missing shell"))?;
    window.update(cx, |_, window, _| {
        after_frames(window, 30, move |window, cx| {
            shell.update(cx, |shell, cx| shell.open_chat(AB.to_owned(), window, cx));
            after_frames(window, 30, move |window, cx| select_and_expect(&shell, window, cx));
        });
    })?;
    std::mem::forget((bridge, events));
    Ok(())
}

/// Drags from the first message into the last, then says what the copy must hold; quits when nothing is selected.
fn select_and_expect(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) {
    if !select(shell, window, cx) {
        eprintln!("copy messages: no drag selected from the first message into the last");
        cx.quit();
        return;
    }
    window.refresh();
    let expected = expected(cx);
    after_frames(window, 10, move |_, _| {
        say(&format!("expect {}", serde_json::json!(expected)));
    });
}

/// What the copy must hold, its times in the locale's formats on the clock the view shows its times on.
fn expected(cx: &App) -> String {
    let locale = copy_time::system_locale(clock::cycle(cx));
    let header = |at: i64, name: &str| format!("[{}] {name}", copy_time::copy_time(at, &Local::now(), &locale));
    [
        vec![header(AT, "Lab Bee"), FIRST.to_owned()],
        vec![
            header(AT + MINUTE, "Lab Ay"),
            "Lab Bee".to_owned(),
            "Hello team".to_owned(),
            "Thanks & noted".to_owned(),
        ],
        vec![
            header(AT + 2 * MINUTE, "Lab Bee"),
            LAST.to_owned(),
            "like 2 heart 1".to_owned(),
        ],
    ]
    .iter()
    .map(|lines| format!("{}\n ", lines.join("\n")))
    .collect::<Vec<_>>()
    .join("\n")
}

/// Drags from the middle of the first message's text to the middle of the last's, found from the laid-out messages
/// area: the press's place is the first, from the top (right of the sender's name, whose click opens a card), where a
/// short drag along its row selects inside the first message; the release's row is then the first from the bottom
/// where a drag from there, the button still down, ends inside the last. The button then goes up there, and the
/// selection must hold the three messages whole. Whether it did.
fn select(shell: &Entity<Shell>, window: &mut Window, cx: &mut App) -> bool {
    let Some(chat) = shell.read(cx).chat().cloned() else {
        return false;
    };
    let Some(area) = chat.read(cx).messages_area().get() else {
        return false;
    };
    let (first, last) = (AT.to_string(), (AT + 2 * MINUTE).to_string());
    let step = gpui::px(4.0);
    let bottom = area.bottom() - step;
    let inside = |chat: &Entity<teams_ui::chat_view::ChatView>, cx: &App, id: &str, len: usize, start: bool| {
        chat.read(cx).text_selection().range().is_some_and(|(from, to)| {
            let spot = if start { from } else { to };
            spot.message.id == id && spot.offset > 0 && spot.offset < len
        })
    };
    let Some(press) = (0..ROWS)
        .flat_map(|row| (5u16..12).map(move |column| (row, column)))
        .map(|(row, column)| {
            gpui::point(
                area.origin.x + gpui::px(f32::from(column) * 30.0),
                area.origin.y + step * f32::from(row),
            )
        })
        .take_while(|at| at.y < bottom)
        .find(|at| {
            drag(window, cx, *at, gpui::point(at.x + gpui::px(40.0), at.y), true);
            inside(&chat, cx, &first, FIRST.len(), true)
        })
    else {
        eprintln!("no press in the first message; the area is {area:?}");
        return false;
    };
    let mut to = bottom;
    while to > press.y {
        let release = gpui::point(press.x, to);
        drag(window, cx, press, release, false);
        if inside(&chat, cx, &last, LAST.len(), false) && inside(&chat, cx, &first, FIRST.len(), true) {
            up(window, cx, release);
            let range = chat.read(cx).text_selection().range();
            let whole = range.as_ref().is_some_and(|(from, to)| {
                from.message.id == first && from.path.is_empty() && to.message.id == last && to.path == [usize::MAX]
            });
            if !whole {
                eprintln!("the button went up, and the selection is not the messages whole: {range:?}");
            }
            return whole;
        }
        to -= step;
    }
    eprintln!("the last drag selected {:?}", chat.read(cx).text_selection().range());
    false
}

/// A press at `from` and a move to `to`; with `release`, the button goes up there too.
fn drag(
    window: &mut Window,
    cx: &mut App,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    release: bool,
) {
    let events = [
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position: from,
            button: gpui::MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }),
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position: to,
            pressed_button: Some(gpui::MouseButton::Left),
            modifiers: gpui::Modifiers::none(),
        }),
    ];
    for event in events {
        window.dispatch_event(event, cx);
    }
    if release {
        up(window, cx, to);
    }
}

/// The left button going up at `at`.
fn up(window: &mut Window, cx: &mut App, at: gpui::Point<gpui::Pixels>) {
    let event = gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
        position: at,
        button: gpui::MouseButton::Left,
        modifiers: gpui::Modifiers::none(),
        click_count: 1,
    });
    window.dispatch_event(event, cx);
}
