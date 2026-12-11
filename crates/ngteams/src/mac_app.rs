//! The running app on macOS's menu bar and Dock, as Teams is there.
//!
//! - **The menu bar** has the app's menu (Hide ngteams ⌘H, Hide Others ⌥⌘H, Show All, Quit ngteams ⌘Q) and a Window
//!   menu (Minimize ⌘M, Close Window ⌘W). Close and Minimize act on the key window as its own buttons do, so a call's
//!   window asks before it closes as it does when its close button is clicked.
//! - **Quit, from anywhere, is the app's quit** ([`crate::app::quit_as_asked`]: the desktop's, as the tray's Quit
//!   is elsewhere, so this run's notifications are withdrawn and every account's engine shut down first): ⌘Q and the
//!   menu's Quit ask it directly; the Dock's Quit and a logout or shutdown, which `AppKit` asks of the app's
//!   delegate (`applicationShouldTerminate:`), are answered "later" and the app's quit begins; once it has ended,
//!   [`crate::run_end::end`] lets `AppKit` terminate the process ([`answer_terminate`]).
//! - **The bundle's `GStreamer`** ([`bundled_gstreamer`]): `ngteams.app` carries `GStreamer`'s runtime in
//!   `Contents/Frameworks/gstreamer/` as `lib/`, `plugins/` and `libexec/` (a dotted folder such as `gstreamer-1.0`
//!   reads as a bundle to `codesign`), so the app names its plugins, scanner and registry to `GStreamer` itself.
//! - **The user's command-line tools** ([`user_tools_path`]): an app started from the Dock or Finder gets launchd's
//!   `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), not the shell's, so Claude Code (`~/.local/bin`) and the Codex CLI
//!   (Homebrew's `/opt/homebrew/bin`) were never found. The folders such tools install into are added at its end.
//! - **The Dock** shows the main window again when its icon is clicked while the app has no window open
//!   ([`reopened`]: closing the window keeps the app in the Dock, `teams_ui::desktop`).
//! - **Links**: `ngteams.app` claims the `msteams:` scheme, and macOS hands a clicked link to the running app's
//!   delegate (`application:openURLs:`), never in its arguments: [`links_given`] keeps each one and
//!   [`open_given_links`] opens them as a link on the command line is opened ([`crate::app::open_link`]); a restart
//!   before they are opened (the first sign-in's) carries one in the next run's arguments ([`take_given_links`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use gpui::{App, AsyncApp, KeyBinding, Menu, MenuItem, actions};
use objc2::MainThreadMarker;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;
use objc2_app_kit::NSApplication;
use teams_ui::l10n::tr;

actions!(ngteams_app, [Quit, Hide, HideOthers, ShowAll, Minimize, CloseWindow]);

/// `AppKit`'s answers to `applicationShouldTerminate:` (`NSApplicationTerminateReply`).
const TERMINATE_NOW: usize = 1;
const TERMINATE_LATER: usize = 2;

/// What asks the app's quit for `AppKit` (the running app's, replaced by each launch).
static ASK_QUIT: Mutex<Option<async_channel::Sender<()>>> = Mutex::new(None);
/// `AppKit` waits for the answer to its terminate.
static TERMINATING: AtomicBool = AtomicBool::new(false);
/// The links macOS handed the app, kept until the running app opens them (a link clicked to launch the app arrives
/// before its accounts run).
static LINKS: LazyLock<(async_channel::Sender<String>, async_channel::Receiver<String>)> =
    LazyLock::new(async_channel::unbounded);

/// The menu bar, its keys and the delegate's terminate, for the app that runs now.
pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
    ]);
    // the user's own quit: the engines get their whole limit, as the tray's Quit gives them
    cx.on_action(|_: &Quit, cx| crate::app::quit_by_user(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, _| key_window(|window| window.performMiniaturize(None)));
    cx.on_action(|_: &CloseWindow, _| key_window(|window| window.performClose(None)));
    cx.set_menus([
        Menu {
            name: "ngteams".into(),
            items: vec![
                MenuItem::action(tr("Hide ngteams"), Hide),
                MenuItem::action(tr("Hide Others"), HideOthers),
                MenuItem::action(tr("Show All"), ShowAll),
                MenuItem::separator(),
                MenuItem::action(tr("Quit ngteams"), Quit),
            ],
            disabled: false,
        },
        Menu {
            // GPUI makes it macOS's Windows menu only by this English name
            name: "Window".into(),
            items: vec![
                MenuItem::action(tr("Minimize"), Minimize),
                MenuItem::action(tr("Close Window"), CloseWindow),
            ],
            disabled: false,
        },
    ]);
    route_terminate(cx);
}

/// Points `GStreamer` at the runtime `ngteams.app` carries, when this program runs from a bundle that has one: its
/// plugins, its plugin scanner, and a registry of the app's own in `~/Library/Caches/ngteams`. What the environment
/// already names is kept. Called first thing in `main`, before any thread starts.
pub fn bundled_gstreamer() {
    let Some(runtime) = std::env::current_exe()
        .ok()
        .and_then(|program| Some(program.parent()?.parent()?.join("Frameworks/gstreamer")))
        .filter(|runtime| runtime.join("plugins").is_dir())
    else {
        return;
    };
    let registry = std::env::var_os("HOME")
        .map(|home| std::path::PathBuf::from(home).join("Library/Caches/ngteams/gstreamer-registry.bin"));
    let names = [
        ("GST_PLUGIN_SYSTEM_PATH_1_0", Some(runtime.join("plugins"))),
        (
            "GST_PLUGIN_SCANNER_1_0",
            Some(runtime.join("libexec/gst-plugin-scanner")),
        ),
        ("GST_REGISTRY_1_0", registry),
    ];
    for (name, value) in names {
        if let Some(value) = value
            && std::env::var_os(name).is_none()
        {
            // SAFETY: `main` calls this before it starts any thread, so nothing reads the environment meanwhile
            unsafe { std::env::set_var(name, value) };
        }
    }
}

/// The folders, under the home folder or absolute, where command-line tools a user installs usually live: Claude
/// Code's installer, pipx and others (`~/.local/bin`), Homebrew on Apple silicon and on Intel, Cargo, Bun, Volta and
/// npm's own prefix.
const TOOL_DIRS: [&str; 8] = [
    "~/.local/bin",
    "~/.claude/local",
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "~/.cargo/bin",
    "~/.bun/bin",
    "~/.volta/bin",
    "~/.npm-global/bin",
];

/// Adds the [`TOOL_DIRS`] that exist and `PATH` lacks to its end, so the AI features find the user's Claude Code and
/// Codex CLI however the app was started (see the module docs). What `PATH` already names keeps its order and comes
/// first. Called first thing in `main`, before any thread starts.
pub fn user_tools_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if let Some(path) = with_tool_dirs(&current, home.as_deref(), std::path::Path::is_dir) {
        // SAFETY: `main` calls this before it starts any thread, so nothing reads the environment meanwhile
        unsafe { std::env::set_var("PATH", path) };
    }
}

/// `path` with each of [`TOOL_DIRS`] that `exists` and it lacks added at its end (one under `~` only with an absolute
/// `home`), its empty entries dropped; `None` when nothing is added or `path` names no folder, as then the system's
/// default search path applies and a set `PATH` would replace it.
fn with_tool_dirs(
    path: &std::ffi::OsStr,
    home: Option<&std::path::Path>,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect();
    let before = dirs.len();
    if before == 0 {
        return None;
    }
    let home = home.filter(|home| home.is_absolute());
    for dir in TOOL_DIRS {
        let dir = match dir.strip_prefix("~/") {
            Some(rest) => match home {
                Some(home) => home.join(rest),
                None => continue,
            },
            None => std::path::PathBuf::from(dir),
        };
        if !dirs.contains(&dir) && exists(&dir) {
            dirs.push(dir);
        }
    }
    (dirs.len() > before).then(|| std::env::join_paths(dirs).ok()).flatten()
}

/// The Dock's icon was clicked with no window open: the main window is shown again (opened over the same models).
pub fn reopened(cx: &mut App) {
    if let Some(desktop) = crate::app::desktop(cx) {
        desktop.update(cx, teams_ui::desktop::Desktop::show);
    }
}

/// macOS handed the app `urls` (`application:openURLs:`, a clicked `msteams:` link): each is kept for
/// [`open_given_links`].
pub fn links_given(urls: Vec<String>) {
    for url in urls {
        if LINKS.0.try_send(url).is_err() {
            log::warn!("a link macOS handed the app isn't opened: its queue is closed");
        }
    }
}

/// Opens each link macOS handed the app, from now on, as a link on the command line is opened. Only the personal
/// app calls it: the lab and read-only modes open no link they are given, and theirs stay in the queue.
pub fn open_given_links(cx: &mut App) {
    let links = LINKS.1.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Ok(url) = links.recv().await {
            log::info!("macOS handed the app a link: it is opened");
            cx.update(|cx| crate::app::open_link(url, cx));
        }
    })
    .detach();
}

/// The links macOS handed the app that aren't opened yet, taken from the queue: a restart's `exec` would lose them,
/// so it carries one to the next run's arguments (a link clicked to launch the app while no account is ready waits
/// through the first sign-in).
#[must_use]
pub fn take_given_links() -> Vec<String> {
    std::iter::from_fn(|| LINKS.1.try_recv().ok()).collect()
}

/// Does `then` with the key window, if there is one.
fn key_window(then: impl FnOnce(&objc2_app_kit::NSWindow)) {
    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    if let Some(window) = NSApplication::sharedApplication(main_thread).keyWindow() {
        then(&window);
    }
}

/// `AppKit`'s terminate (the Dock's Quit, a logout) asks the app's quit from now on.
fn route_terminate(cx: &mut App) {
    let (ask, asked) = async_channel::bounded(1);
    *ASK_QUIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ask);
    cx.spawn(async move |cx: &mut AsyncApp| {
        while asked.recv().await.is_ok() {
            log::info!("the app quits: macOS asked it to (the Dock's Quit, a logout)");
            cx.update(crate::app::quit_as_asked);
        }
    })
    .detach();
    let Some(delegate) = AnyClass::get(c"GPUIApplicationDelegate") else {
        log::warn!("the Dock's Quit ends the app at once: GPUI's app delegate wasn't found");
        return;
    };
    let should_terminate: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize = should_terminate;
    // SAFETY: the two signatures differ only in their arguments and result; the runtime calls the method through
    // `Imp` with the types it is added with below, which are `should_terminate`'s.
    let imp = unsafe {
        std::mem::transmute::<unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize, Imp>(
            should_terminate,
        )
    };
    // SAFETY: the types (`NSApplicationTerminateReply` is an `NSUInteger`, then self, _cmd and the sender) are
    // `should_terminate`'s; the class is GPUI's registered delegate class, alive for the process. Added once: a second
    // add answers NO and changes nothing.
    unsafe {
        objc2::ffi::class_addMethod(
            std::ptr::from_ref(delegate).cast_mut(),
            sel!(applicationShouldTerminate:),
            imp,
            c"Q@:@".as_ptr(),
        );
    }
}

/// `applicationShouldTerminate:`: "later", and the app's quit asked; "now" when no app runs to ask it of.
unsafe extern "C-unwind" fn should_terminate(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    let asked = ASK_QUIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        // a quit already asked (the channel full) ends the same way
        .is_some_and(|ask| !matches!(ask.try_send(()), Err(async_channel::TrySendError::Closed(()))));
    if asked {
        TERMINATING.store(true, Ordering::SeqCst);
        TERMINATE_LATER
    } else {
        TERMINATE_NOW
    }
}

/// When `AppKit` waits for the answer to its terminate, the app's quit has ended: it is told to go on, and the
/// process ends inside `AppKit` (its terminate). Answers whether it was waiting.
pub(crate) fn answer_terminate(cx: &mut App) -> bool {
    if !TERMINATING.swap(false, Ordering::SeqCst) {
        return false;
    }
    // answered outside the app's update: GPUI's own quit, which `AppKit`'s terminate calls, takes the app
    cx.spawn(async move |_: &mut AsyncApp| {
        // `AppKit` ends the process inside it: `main` never gets to its own call
        teams_media::video::effects::before_exit();
        if let Some(main_thread) = MainThreadMarker::new() {
            NSApplication::sharedApplication(main_thread).replyToApplicationShouldTerminate(true);
        }
    })
    .detach();
    true
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::Path;

    use super::with_tool_dirs;

    #[test]
    fn launchds_path_gains_the_tool_folders_that_exist_at_its_end() {
        let home = Path::new("/Users/someone");
        let present = ["/Users/someone/.local/bin", "/opt/homebrew/bin"];
        let path = with_tool_dirs(OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin"), Some(home), |dir| {
            present.iter().any(|present| dir == Path::new(present))
        });
        assert_eq!(
            path.as_deref(),
            Some(OsStr::new(
                "/usr/bin:/bin:/usr/sbin:/sbin:/Users/someone/.local/bin:/opt/homebrew/bin"
            ))
        );
    }

    #[test]
    fn a_folder_already_on_the_path_keeps_its_place_and_nothing_added_is_none() {
        let path = with_tool_dirs(OsStr::new("/opt/homebrew/bin:/usr/bin"), None, |dir| {
            dir == Path::new("/opt/homebrew/bin")
        });
        assert_eq!(path, None);
    }

    #[test]
    fn without_a_home_only_the_absolute_folders_are_looked_at() {
        let path = with_tool_dirs(OsStr::new("/usr/bin"), None, |_| true);
        assert_eq!(
            path.as_deref(),
            Some(OsStr::new("/usr/bin:/opt/homebrew/bin:/usr/local/bin"))
        );
    }

    #[test]
    fn an_empty_path_is_left_alone_and_a_relative_home_is_ignored() {
        assert_eq!(
            with_tool_dirs(OsStr::new(""), Some(Path::new("/Users/someone")), |_| true),
            None
        );
        let path = with_tool_dirs(OsStr::new("/usr/bin::/bin"), Some(Path::new("")), |_| true);
        assert_eq!(
            path.as_deref(),
            Some(OsStr::new("/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin"))
        );
    }
}
