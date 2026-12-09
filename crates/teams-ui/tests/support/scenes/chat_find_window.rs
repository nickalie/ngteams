//! Find in chat beside a chat and a channel over synthetic data, rendered in the private UI sandbox in Teams Light and
//! Dark: the pane as Ctrl+F opens it ("empty"), the hits of a search ("results"), a hit the keyboard is on
//! ("keyboard"), a search with no hits ("none"), a store that does not answer ("failed"), a channel's hits
//! ("channel"), the date's and the sender's menus ("date", "from") and a channel's details ("details"). QA of task 1195
//! adds a channel's search with no hits and one that fails ("channel-none", "channel-failed"), and the chips of the
//! filters that are on ("chips"). Its fixes add a found reply's thread opened beside the pane ("channel-thread") and a
//! channel whose team has no group id, with no store answer ("channel-nogroup-failed"). A group chat's header in a
//! window 640 px wide, the pane closed and open ("narrow-closed", "narrow-open"), keeps its rename pencil.
//! Screenshots go to `target/ui-shots/chat-find-*.png`. Never reaches a tenant.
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
use teams_store::{ChannelKind, Conversation, ConversationKind, Member, Message, Team, TeamChannel};
use teams_ui::{
    Bridge, Core, Models, ViewTrace,
    settings::{Settings, SettingsModel},
    shell::{Shell, ShellParts},
    theme::{Appearance, DARK_KEY, LIGHT_KEY},
};
use tokio::sync::mpsc;
#[path = "../window_fixture.rs"]
mod fixture;
use fixture::{Running, Sandbox, SandboxResult, sandbox_or_skip};

const CHILD: &str = "TEAMS_UI_CHAT_FIND_WINDOW";
const PAGES: [&str; 14] = [
    "empty",
    "results",
    "keyboard",
    "none",
    "failed",
    "channel",
    "date",
    "from",
    "details",
    "channel-none",
    "channel-failed",
    "chips",
    "channel-thread",
    "channel-nogroup-failed",
];
/// The pages in a window 640 px wide.
const NARROW_PAGES: [&str; 2] = ["narrow-closed", "narrow-open"];
const NARROW: (u32, u32) = (640, 800);
const AB: &str = "19:00000000-0000-4000-8000-00000000000a_00000000-0000-4000-8000-00000000000b@unq.gbl.spaces";
const GROUP: &str = "19:00000000000000000000000000000group@thread.v2";
const CHANNEL: &str = "19:channel0001@thread.tacv2";
const LAB_C: &str = "8:orgid:00000000-0000-4000-8000-00000000000c";
/// 2026-01-01T12:00:00Z, ms.
const NOON: i64 = 1_767_268_800_000;
const HOUR: i64 = 3_600_000;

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
            eprintln!("chat find window: {error}");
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
    let Some(sandbox) = sandbox_or_skip("chat find")? else {
        return Ok(());
    };
    for (theme, name) in [(LIGHT_KEY, "light"), (DARK_KEY, "dark")] {
        for page in PAGES {
            shot(&sandbox, theme, name, page).map_err(|error| format!("{error}{}", sandbox.logs()))?;
        }
    }
    drop(sandbox);
    let Some(sandbox) = fixture::sized_sandbox_or_skip("chat find narrow", Some(NARROW))? else {
        return Ok(());
    };
    for (theme, name) in [(LIGHT_KEY, "light"), (DARK_KEY, "dark")] {
        for page in NARROW_PAGES {
            shot(&sandbox, theme, name, page).map_err(|error| format!("{error}{}", sandbox.logs()))?;
        }
    }
    Ok(())
}

fn shot(sandbox: &Sandbox, theme: &str, name: &str, page: &str) -> SandboxResult {
    let mode = format!("{theme}:{page}");
    let child = sandbox.spawn(&std::env::current_exe()?, &[], &[(CHILD, &mode)])?;
    let mut running = Running::new(child)?;
    running
        .line_where(Duration::from_secs(90), |line| line == "ready")
        .map_err(|error| running.fail(&format!("no ready: {error:?}")))?;
    let file = format!("chat-find-{page}-{name}.png");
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

fn after_frames(window: &mut Window, n: usize, done: impl FnOnce(&mut Window, &mut App) + 'static) {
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
            window.refresh();
        }
    });
    window.refresh();
}

fn chat(id: &str, kind: ConversationKind, topic: Option<&str>, last: i64) -> Conversation {
    Conversation {
        id: id.to_owned(),
        kind,
        topic: topic.map(str::to_owned),
        version: 1,
        last_activity: Some(last),
    }
}

fn message(conversation: &str, id: i64, sender: &str, name: &str, content: &str) -> Message {
    Message {
        conversation_id: conversation.to_owned(),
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

/// The a–b chat's made-up talk about a launch, each line a few hours after the one before: plain text, as the store's
/// index and so its snippets hold it.
const TALK: [(&str, &str); 8] = [
    ("b", "Shall we plan the launch for next week?"),
    ("a", "Yes, the launch checklist is in the shared folder."),
    ("b", "I added the rooms to the checklist."),
    ("a", "Good. Who writes the launch notes?"),
    ("b", "I can write the notes on Thursday."),
    (
        "a",
        "Then we review the launch notes on Friday morning, before the team meeting at ten.",
    ),
    ("b", "See you at the review."),
    // the store's text keeps its paragraph's line break
    ("a", "The launch went well, thanks all!\n"),
];

fn seed(core: &FakeCore) {
    core.conversations
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .extend([
            chat(AB, ConversationKind::OneToOne, None, NOON),
            chat(GROUP, ConversationKind::Group, Some("Lunch crew"), NOON - HOUR),
            chat(CHANNEL, ConversationKind::Channel, Some("General"), NOON - 2 * HOUR),
        ]);
    let mut messages = core.messages.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let count = i64::try_from(TALK.len()).unwrap_or(0);
    let talk = TALK
        .iter()
        .zip(0..)
        .map(|((who, text), n)| {
            let (mri, name) = if *who == "a" {
                (LAB_A, "Synthetic Ay")
            } else {
                (LAB_B, "Synthetic Bee")
            };
            message(AB, NOON - (count - n) * 7 * HOUR, mri, name, text)
        })
        .collect();
    messages.insert(AB.to_owned(), talk);
    messages.insert(
        GROUP.to_owned(),
        vec![message(GROUP, NOON - HOUR, LAB_C, "Synthetic Sea", "Lunch?")],
    );
    let post = NOON - 3 * HOUR;
    messages.insert(
        CHANNEL.to_owned(),
        vec![
            message(
                CHANNEL,
                post,
                LAB_B,
                "Synthetic Bee",
                "The launch date is set for Monday.",
            ),
            message(
                CHANNEL,
                NOON - 2 * HOUR,
                LAB_C,
                "Synthetic Sea",
                "Great, I will tell the launch team.",
            ),
        ],
    );
    drop(messages);
    core.roots
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            CHANNEL.to_owned(),
            vec![
                (post.to_string(), post.to_string()),
                ((NOON - 2 * HOUR).to_string(), post.to_string()),
            ],
        );
    let mut members = core.members.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    members.insert(
        AB.to_owned(),
        [LAB_A, LAB_B].iter().map(|mri| Member::new(mri, None)).collect(),
    );
    members.insert(
        GROUP.to_owned(),
        [LAB_A, LAB_B, LAB_C].iter().map(|mri| Member::new(mri, None)).collect(),
    );
    drop(members);
    let mut names = core.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    names.insert(LAB_A.to_owned(), "Synthetic Ay".to_owned());
    names.insert(LAB_B.to_owned(), "Synthetic Bee".to_owned());
    names.insert(LAB_C.to_owned(), "Synthetic Sea".to_owned());
    drop(names);
    seed_team(core);
}

/// The made-up team and its channel.
fn seed_team(core: &FakeCore) {
    *core.teams.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(vec![Team {
        id: CHANNEL.to_owned(),
        name: "Made-up rocket".to_owned(),
        archived: false,
        // the service is asked in the channel only when the team has its group id
        group_id: Some("00000000-0000-4000-8000-0000000000aa".to_owned()),
        mailbox: None,
        owner: false,
        can_add_channel: false,
        can_add_private_channel: false,
        about: teams_store::TeamAbout::default(),
        channels: vec![TeamChannel {
            id: CHANNEL.to_owned(),
            name: "Launch".to_owned(),
            general: true,
            kind: ChannelKind::Standard,
            about: teams_store::ChannelAbout::default(),
            shown: true,
        }],
    }]);
}

fn child(value: &str) -> SandboxResult {
    fixture::window_allowed()?;
    let (theme, page) = value.split_once(':').ok_or("bad child mode")?;
    let theme = if theme == DARK_KEY { DARK_KEY } else { LIGHT_KEY };
    let page = page.to_owned();
    let application = fixture::application().with_assets(teams_ui::AppAssets);
    application.run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if let Err(error) = open(theme, page, cx) {
            eprintln!("chat find open: {error}");
            cx.quit();
        }
    });
    Ok(())
}

fn open(theme: &'static str, page: String, cx: &mut App) -> gpui::Result<()> {
    let core = Arc::new(FakeCore::default());
    seed(&core);
    if page == "channel-nogroup-failed"
        && let Some(teams) = core
            .teams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
    {
        teams[0].group_id = None;
    }
    let stopper = Arc::clone(&core);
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
    let window = teams_ui::window::open(cx, "ngteams-chat-find-test", "Find in chat".into(), parts)?;
    let root = teams_ui::window::content(window, cx).ok_or_else(|| std::io::Error::other("missing shell"))?;
    let shell = root
        .read(cx)
        .shell_in(cx)
        .cloned()
        .ok_or_else(|| std::io::Error::other("missing shell"))?;
    window.update(cx, |_, window, _| {
        after_frames(window, 30, move |window, cx| {
            step(&shell, &page, window, cx);
            after_frames(window, 30, move |window, cx| {
                then((&shell, &stopper), &page, window, cx);
                after_frames(window, 30, |_, _| say("ready"));
            });
        });
    })?;
    std::mem::forget((bridge, events));
    Ok(())
}

/// Opens the page's chat or channel, then Find in chat over it.
fn step(shell: &Entity<Shell>, page: &str, window: &mut Window, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        if page.starts_with("channel") || page == "details" {
            shell.open_channel_id(CHANNEL.to_owned(), window, cx);
        } else if page.starts_with("narrow") {
            shell.open_chat(GROUP.to_owned(), window, cx);
        } else {
            shell.open_chat(AB.to_owned(), window, cx);
        }
        if page == "details" {
            shell.toggle_channel_details(CHANNEL, cx);
        } else if page != "narrow-closed" {
            shell.find_in_chat(window, cx);
        }
    });
}

/// The page's search, once the pane shows.
fn then((shell, core): (&Entity<Shell>, &Arc<FakeCore>), page: &str, window: &mut Window, cx: &mut App) {
    let Some(find) = shell.read(cx).chat_find().cloned() else {
        return;
    };
    let query = match page {
        "empty" | "details" | "narrow-open" => return,
        "none" | "channel-none" => "zeppelin",
        _ => "launch",
    };
    if page.ends_with("failed") {
        *core.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
    }
    find.update(cx, |find, cx| {
        find.set_query(query, window, cx);
        find.search(cx);
    });
    if page == "keyboard" {
        let find = find.clone();
        after_frames(window, 10, move |window, cx| {
            find.update(cx, |find, cx| {
                find.enter_results(window, cx);
                find.move_highlight(1, window, cx);
            });
        });
    }
    if page == "channel-thread" {
        let find = find.clone();
        after_frames(window, 10, move |_, cx| find.update(cx, |find, cx| find.open(0, cx)));
    }
    if page == "chips" {
        find.update(cx, |find, cx| {
            find.set_date(Some(teams_ui::chat_find::DateFilter::ThisMonth), cx);
            find.pick_sender(LAB_B, cx);
            find.toggle_attachment(cx);
        });
    }
    if page == "date" || page == "from" {
        let find = find.clone();
        let popup = page.to_owned();
        after_frames(window, 10, move |window, cx| {
            find.update(cx, |find, cx| find.toggle_popup(&popup, window, cx));
        });
    }
}
