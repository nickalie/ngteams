//! The updates' flow in the app, end to end against a local fake release feed and a disposable installation in a
//! temporary folder: the check, the button's states, the download, the install and the restart asked of `main`.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::TestAppContext;
use teams_ui::update::{self as button, UpdateStatus, Waiting};
use teams_update::fakes::{Feed, Reply, archive_bytes, program, publish, tree};
use teams_update::{Format, IDENTITY, Installation, NixInstall, Places, Restart, Source, Version};

use super::{
    EVERY, Flow, NO_WAIT_GIVEN, RETRY_MARGIN, Started, Updater, check, deferral, found_release, percent, start,
    updating_build,
};

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn places(executable: PathBuf, home: &Path) -> Places {
    Places {
        executable,
        appimage: None,
        appdir: None,
        stage_dir: home.join("data/updates"),
        protected: vec![home.join("data"), home.join("config")],
    }
}

/// A test's app: the updater over `installation` and `feed`, what holds its restart up in `holds`, and what it asked
/// of `main` and of the quit.
struct App {
    restart: Rc<Cell<Option<Restart>>>,
    quits: Rc<Cell<u32>>,
    holds: Rc<Cell<Option<Waiting>>>,
}

fn started(cx: &mut TestAppContext, installation: Installation, feed: &Feed) -> App {
    started_with(cx, installation, feed, None)
}

/// [`started`], with the checks that run by themselves when `first_check` is given.
fn started_with(
    cx: &mut TestAppContext,
    installation: Installation,
    feed: &Feed,
    first_check: Option<Duration>,
) -> App {
    let app = App {
        restart: Rc::default(),
        quits: Rc::default(),
        holds: Rc::default(),
    };
    let (restart, quits, holds) = (Rc::clone(&app.restart), Rc::clone(&app.quits), Rc::clone(&app.holds));
    let source = Source::local(&feed.base);
    cx.update(|cx| {
        start(
            Started {
                updater: Updater {
                    current: version("0.1.0.5"),
                    installation,
                    source,
                },
                holds: Rc::new(move |_| holds.get()),
                restart,
                quit: Rc::new(move |_| quits.set(quits.get() + 1)),
                first_check,
            },
            cx,
        );
    });
    app
}

fn checked(cx: &mut TestAppContext) {
    let checking = cx.update(check);
    assert!(checking.is_some(), "a check runs");
    cx.run_until_parked();
}

fn pressed(cx: &mut TestAppContext) -> Option<gpui::SharedString> {
    let waiting = cx.update(button::press);
    cx.run_until_parked();
    waiting
}

fn status(cx: &mut TestAppContext) -> UpdateStatus {
    cx.update(|cx| button::status(cx))
}

/// An unpacked release of 0.1.0.5 in `home`, and a feed offering `asset_version`'s archive (its bytes).
fn archive_case(home: &Path, asset_version: &str) -> (Installation, Feed, Vec<u8>) {
    let root = home.join("opt/ngteams");
    tree(&root, "0.1.0.5", Format::Archive).unwrap();
    let installation = Installation::detect(&places(root.join("usr/bin/ngteams"), home)).unwrap();
    let feed = Feed::start().unwrap();
    let asset = Format::Archive.asset(version(asset_version));
    let bytes = archive_bytes(asset_version, |_| {}).unwrap();
    publish(&feed, &format!("v{asset_version}"), &asset, &bytes);
    (installation, feed, bytes)
}

#[gpui::test]
fn a_newer_release_downloads_by_itself_and_the_press_restarts_into_it(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let root = installation.root().to_path_buf();
    let app = started(cx, installation, &feed);
    assert_eq!(status(cx), UpdateStatus::None, "nothing before a check");
    checked(cx);
    // downloaded and verified after the check, with no press: only the restart is offered
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    assert_eq!(
        fs::read_to_string(root.join(IDENTITY)).unwrap(),
        "0.1.0.5\n",
        "nothing installed before the press"
    );
    assert_eq!(app.quits.get(), 0);
    assert!(cx.update(check).is_none(), "no check while a download waits");
    assert_eq!(pressed(cx), None);
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.7\n");
    assert_eq!(
        app.restart.take().map(|restart| restart.program),
        Some(root.join("usr/bin/ngteams"))
    );
    assert_eq!(app.quits.get(), 1, "the app quits for its restart");
    assert_eq!(status(cx), UpdateStatus::Installing("0.1.0.7".into()));
    // no check while the update is in
    assert!(cx.update(check).is_none());
}

/// Downloads 0.1.0.7 in a first run of `installation` and quits before the press, as the app does.
fn quit_with_a_download(cx: &mut TestAppContext, installation: &Installation, feed: &Feed) {
    let _first = started(cx, installation.clone(), feed);
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    drop(cx.update(gpui::App::remove_global::<Flow>));
    cx.update(|cx| button::set_status(UpdateStatus::None, cx));
}

#[gpui::test]
fn a_download_a_quit_left_offers_its_restart_at_the_next_start_with_no_check(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let root = installation.root().to_path_buf();
    quit_with_a_download(cx, &installation, &feed);
    let asked = checks(&feed);
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    let app = started(cx, installation, &feed);
    cx.run_until_parked();
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    assert!(cx.update(check).is_none(), "no check while a download waits");
    assert_eq!(checks(&feed), asked, "GitHub isn't asked again");
    assert_eq!(pressed(cx), None);
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.7\n");
    assert_eq!(app.quits.get(), 1, "the app quits for its restart");
}

#[gpui::test]
fn an_earlier_download_the_release_doesnt_list_is_not_offered(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    quit_with_a_download(cx, &installation, &feed);
    let asset = Format::Archive.asset(version("0.1.0.7"));
    feed.serve(
        "/download/v0.1.0.7/SHA256SUMS",
        Reply::ok(format!("{}  {asset}\n", "0".repeat(64))),
    );
    let _app = started(cx, installation, &feed);
    cx.run_until_parked();
    assert_eq!(status(cx), UpdateStatus::None);
    // nothing waits, so the next check runs and downloads again
    assert!(cx.update(check).is_some());
}

#[gpui::test]
fn an_earlier_download_that_cant_be_confirmed_now_waits_for_the_next_start(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    quit_with_a_download(cx, &installation, &feed);
    let sums = "/download/v0.1.0.7/SHA256SUMS";
    feed.serve(sums, Reply::status("503 Service Unavailable"));
    let _second = started(cx, installation.clone(), &feed);
    cx.run_until_parked();
    assert_eq!(status(cx), UpdateStatus::None);
    drop(cx.update(gpui::App::remove_global::<Flow>));
    let asset = Format::Archive.asset(version("0.1.0.7"));
    publish(&feed, "v0.1.0.7", &asset, &archive_bytes("0.1.0.7", |_| {}).unwrap());
    let _third = started(cx, installation, &feed);
    cx.run_until_parked();
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
}

#[gpui::test]
fn an_earlier_download_this_runs_own_download_overtook_is_kept_for_the_next_start(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let _app = started(cx, installation.clone(), &feed);
    cx.run_until_parked();
    // the earlier run's download arrives while this run's own is under way
    let source = Source::local(&feed.base);
    let release = source.check(&installation, version("0.1.0.5")).unwrap().unwrap();
    let earlier = source.prepare(&installation, &release, |_, _| {}).unwrap();
    cx.update(|cx| cx.global_mut::<Flow>().busy = true);
    let found = teams_update::Resumed {
        removed: 0,
        prepared: Some(earlier),
        dropped: Vec::new(),
    };
    cx.update(|cx| super::resumed(found, cx));
    let parent = installation.root().parent().unwrap().to_path_buf();
    let kept: Vec<_> = fs::read_dir(&parent)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".ngteams-update-"))
        .collect();
    assert_eq!(kept.len(), 1, "kept for the next start");
    assert!(kept[0].path().join("ready").is_file());
}

#[gpui::test]
fn a_press_after_an_earlier_download_failed_to_install_checks_again(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let root = installation.root().to_path_buf();
    quit_with_a_download(cx, &installation, &feed);
    let _app = started(cx, installation, &feed);
    cx.run_until_parked();
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    // something else updates the installation before the press
    fs::write(root.join(IDENTITY), "0.1.0.6\n").unwrap();
    pressed(cx);
    assert!(matches!(status(cx), UpdateStatus::Failed { .. }), "{:?}", status(cx));
    let asked = checks(&feed);
    pressed(cx);
    assert_eq!(checks(&feed), asked + 1, "the press checks");
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
}

/// A NixOS install of 0.1.0.5 in `home`, and a feed offering 0.1.0.7.
fn nix_case(home: &Path) -> (Installation, Feed) {
    let root = home.join("store/ngteams-unwrapped/opt/ngteams");
    tree(&root, "0.1.0.5", Format::Nix(NixInstall::NixOs)).unwrap();
    let installation = Installation::detect(&places(root.join("usr/bin/ngteams"), home)).unwrap();
    let feed = Feed::start().unwrap();
    publish_nix_release(&feed);
    (installation, feed)
}

fn publish_nix_release(feed: &Feed) {
    let asset = Format::Archive.asset(version("0.1.0.7"));
    publish(feed, "v0.1.0.7", &asset, &archive_bytes("0.1.0.7", |_| {}).unwrap());
}

#[gpui::test]
fn a_nix_install_downloads_nothing_and_its_press_copies_the_nix_command(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed) = nix_case(home.path());
    let root = installation.root().to_path_buf();
    let app = started(cx, installation, &feed);
    checked(cx);
    let command = "sudo nix flake update ngteams --flake /etc/nixos && sudo nixos-rebuild switch --flake /etc/nixos";
    assert_eq!(
        status(cx),
        UpdateStatus::Manual {
            version: "0.1.0.7".into(),
            says: NixInstall::NixOs.says().into(),
            command: Some(command.into()),
        }
    );
    assert!(
        !feed.requests().iter().any(|request| request.contains("/download/")),
        "nothing downloaded"
    );
    assert_eq!(pressed(cx), Some(format!("Copied: {command}").into()));
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(command.to_owned())
    );
    assert_eq!(app.quits.get(), 0);
    assert!(app.restart.take().is_none());
    // the next check finds the same release and shows the same
    checked(cx);
    assert!(matches!(status(cx), UpdateStatus::Manual { .. }));
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.5\n");
}

#[gpui::test]
fn a_call_or_an_unsent_message_holds_the_restart_until_the_press(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let root = installation.root().to_path_buf();
    let app = started(cx, installation, &feed);
    app.holds.set(Some(Waiting::Call));
    checked(cx);
    // the download goes on during a call
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    assert_eq!(
        fs::read_to_string(root.join(IDENTITY)).unwrap(),
        "0.1.0.5\n",
        "nothing installed yet"
    );
    assert!(cx.update(check).is_none(), "no check while a download waits");
    // pressed while the call is up: it says so, and nothing happens
    assert_eq!(pressed(cx), Some(Waiting::Call.says().into()));
    app.holds.set(Some(Waiting::Unsent));
    assert_eq!(pressed(cx), Some(Waiting::Unsent.says().into()));
    assert_eq!(app.quits.get(), 0);
    app.holds.set(None);
    assert_eq!(pressed(cx), None);
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.7\n");
    assert_eq!(app.quits.get(), 1);
    assert!(app.restart.take().is_some());
}

/// The button says Update failed for 0.1.0.7's download, which didn't match its checksum.
fn failed_at_its_checksum(cx: &mut TestAppContext) {
    let UpdateStatus::Failed { version, reason } = status(cx) else {
        panic!("{:?}", status(cx));
    };
    assert_eq!(version, "0.1.0.7");
    assert!(reason.contains("SHA256SUMS"), "{reason}");
}

#[gpui::test]
fn a_bad_download_says_update_failed_and_the_next_check_or_a_press_tries_again(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, bytes) = archive_case(home.path(), "0.1.0.7");
    let root = installation.root().to_path_buf();
    let asset = Format::Archive.asset(version("0.1.0.7"));
    let path = format!("/download/v0.1.0.7/{asset}");
    feed.serve(&path, Reply::ok(vec![0; 10]));
    let app = started(cx, installation, &feed);
    let downloads = || feed.requests().iter().filter(|asked| asked.contains(&path)).count();
    checked(cx);
    failed_at_its_checksum(cx);
    assert_eq!(downloads(), 1);
    // the next check downloads again by itself: still bad, still said
    checked(cx);
    failed_at_its_checksum(cx);
    assert_eq!(downloads(), 2, "the next check downloads again");
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.5\n");
    assert_eq!(app.quits.get(), 0);
    // a rate limit of the next check holds the press back too, until GitHub's wait is over
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    checked(cx);
    failed_at_its_checksum(cx);
    assert_eq!(pressed(cx), None);
    assert_eq!(downloads(), 2, "no download during the rate limit");
    cx.executor().advance_clock(NO_WAIT_GIVEN + RETRY_MARGIN);
    // the release's file mended: the press downloads it again at once, and offers the restart
    feed.serve(&path, Reply::ok(bytes));
    assert_eq!(pressed(cx), None);
    assert_eq!(downloads(), 3, "the press downloads again");
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.5\n");
    assert_eq!(app.quits.get(), 0);
    assert_eq!(pressed(cx), None);
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.7\n");
    assert_eq!(app.quits.get(), 1);
}

#[gpui::test]
fn a_download_cut_by_the_network_or_a_rate_limit_shows_nothing_and_the_next_check_tries_again(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, bytes) = archive_case(home.path(), "0.1.0.7");
    let asset = Format::Archive.asset(version("0.1.0.7"));
    let path = format!("/download/v0.1.0.7/{asset}");
    let app = started(cx, installation, &feed);
    feed.serve(&path, Reply::status("429 Too Many Requests"));
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::None, "a rate limit");
    assert!(cx.update(check).is_none(), "no request before GitHub's wait");
    cx.executor().advance_clock(NO_WAIT_GIVEN + RETRY_MARGIN);
    // the connection lost part way through the download
    feed.serve(&path, Reply::cut(bytes.clone()));
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::None, "a download cut short");
    feed.serve(&path, Reply::ok(bytes));
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    assert_eq!(app.quits.get(), 0);
}

#[gpui::test]
fn offline_rate_limited_or_nothing_newer_shows_nothing(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.5");
    let app = started(cx, installation, &feed);
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::None, "the running version");
    for answer in ["403 Forbidden", "500 Internal Server Error", "429 Too Many Requests"] {
        feed.serve("/latest", Reply::status(answer));
        checked(cx);
        assert_eq!(status(cx), UpdateStatus::None, "{answer}");
    }
    cx.executor().advance_clock(NO_WAIT_GIVEN + RETRY_MARGIN);
    drop(feed);
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::None);
    // nothing offered: a press does nothing
    assert_eq!(pressed(cx), None);
    assert_eq!(app.quits.get(), 0);
}

#[gpui::test]
fn a_closed_password_prompt_keeps_the_download_for_the_next_press(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("opt/ngteams");
    tree(&root, "0.1.0.5", Format::Deb).unwrap();
    let prompter = home.path().join("pkexec");
    program(&prompter, "#!/bin/sh\nexit 126\n").unwrap();
    let installation = Installation::detect(&places(root.join("usr/bin/ngteams"), home.path()))
        .unwrap()
        .with_prompter(prompter.clone());
    let feed = Feed::start().unwrap();
    publish(&feed, "v0.1.0.6", &Format::Deb.asset(version("0.1.0.6")), b"package");
    let app = started(cx, installation, &feed);
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.6".into()));
    // the password prompt comes only with the press
    assert_eq!(pressed(cx), None);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.6".into()));
    assert_eq!(app.quits.get(), 0);
    // the prompt answered this time (the package manager faked away): installed without another download
    feed.serve(
        "/download/v0.1.0.6/ngteams_0.1.0.6-1_amd64.deb",
        Reply::status("404 Not Found"),
    );
    program(&prompter, "#!/bin/sh\nexit 0\n").unwrap();
    assert_eq!(pressed(cx), None);
    assert_eq!(app.quits.get(), 1);
    assert_eq!(
        app.restart.take().map(|restart| restart.program),
        Some(fs::canonicalize(root.join("usr/bin/ngteams")).unwrap())
    );
    // the package manager failing: said, nothing kept
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("opt/ngteams");
    tree(&root, "0.1.0.5", Format::Pacman).unwrap();
    let prompter = home.path().join("pkexec-failing");
    program(
        &prompter,
        "#!/bin/sh\necho 'error: failed to commit transaction' >&2\nexit 1\n",
    )
    .unwrap();
    let installation = Installation::detect(&places(root.join("usr/bin/ngteams"), home.path()))
        .unwrap()
        .with_prompter(prompter);
    publish(&feed, "v0.1.0.6", &Format::Pacman.asset(version("0.1.0.6")), b"package");
    let failing = started(cx, installation, &feed);
    checked(cx);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.6".into()));
    assert_eq!(pressed(cx), None);
    let UpdateStatus::Failed { reason, .. } = status(cx) else {
        panic!("{:?}", status(cx));
    };
    assert!(reason.contains("failed to commit transaction"), "{reason}");
    assert_eq!(failing.quits.get(), 0);
}

#[test]
fn only_a_release_build_without_a_lab_marker_or_test_support_updates() {
    let release = Some(version("0.1.0.5"));
    assert_eq!(updating_build(release, None, false), release);
    assert_eq!(updating_build(release, Some(""), false), release);
    assert_eq!(updating_build(release, Some("1"), false), None, "a lab build");
    assert_eq!(updating_build(release, None, true), None, "a test-support build");
    assert_eq!(updating_build(None, None, false), None, "a source build");
    // this test binary is none of them
    let paths = crate::accounts_file::PersonalPaths::new(
        PathBuf::from("/nonexistent/config"),
        PathBuf::from("/nonexistent/data"),
    );
    assert!(super::for_this_run(&paths).is_none());
}

#[test]
fn progress_is_whole_percent() {
    assert_eq!(percent(0, 0), 0);
    assert_eq!(percent(0, 10), 0);
    assert_eq!(percent(5, 10), 50);
    assert_eq!(percent(10, 10), 100);
    assert_eq!(percent(20, 10), 100);
    assert_eq!(percent(u64::MAX, u64::MAX), 100);
}

#[gpui::test]
fn a_hold_arriving_during_the_package_prompt_waits_for_a_restart_without_reinstalling(cx: &mut TestAppContext) {
    for hold in [Waiting::Call, Waiting::Unsent] {
        hold_arriving_during_the_package_prompt(hold, cx);
    }
}

/// One hold (`hold`) that arrives while the package prompt is open, as the test above runs it.
fn hold_arriving_during_the_package_prompt(hold: Waiting, cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("opt/ngteams");
    tree(&root, "0.1.0.5", Format::Deb).unwrap();
    let prompter = home.path().join("pkexec");
    let installed = home.path().join("installed");
    program(&prompter, &format!("#!/bin/sh\ntouch '{}'\n", installed.display())).unwrap();
    let installation = Installation::detect(&places(root.join("usr/bin/ngteams"), home.path()))
        .unwrap()
        .with_prompter(prompter.clone());
    let feed = Feed::start().unwrap();
    let asset = Format::Deb.asset(version("0.1.0.6"));
    publish(&feed, "v0.1.0.6", &asset, b"package");
    let app = started(cx, installation, &feed);
    let completed = installed.clone();
    let released = Rc::new(Cell::new(false));
    let resumed = Rc::clone(&released);
    // No hold before installation; one exists by the time the prompt returns.
    cx.update(|cx| {
        button::holds_with(
            Rc::new(move |_| (completed.exists() && !resumed.get()).then_some(hold)),
            cx,
        );
    });
    checked(cx);
    assert!(!installed.exists(), "the download alone asks for no password");
    assert_eq!(pressed(cx), None);
    assert!(installed.exists());
    assert_eq!(app.quits.get(), 0);
    assert!(app.restart.take().is_none(), "no restart armed while held");
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.6".into()));
    assert_eq!(pressed(cx), Some(hold.says().into()));
    assert!(cx.update(check).is_none());
    // Neither download nor installation may run again on the later press.
    feed.serve(&format!("/download/v0.1.0.6/{asset}"), Reply::status("404 Not Found"));
    fs::remove_file(prompter).unwrap();
    released.set(true);
    cx.run_until_parked();
    assert_eq!(app.quits.get(), 0, "clearing the hold never restarts automatically");
    assert_eq!(pressed(cx), None);
    assert_eq!(app.quits.get(), 1);
    assert_eq!(pressed(cx), None);
    assert_eq!(app.quits.get(), 1, "a second press while quitting does nothing");
    assert_eq!(
        app.restart.take().map(|restart| restart.program),
        Some(fs::canonicalize(root.join("usr/bin/ngteams")).unwrap())
    );
}

#[test]
fn path_lookup_failure_is_logged_with_the_reason() {
    let lines = crate::log_capture::logged(|| {
        assert!(super::for_this_copy::<()>(Err(std::io::Error::other("synthetic current_exe failure"))).is_none());
        assert_eq!(super::for_this_copy::<u8>(Ok::<_, std::io::Error>(7)), Some(7));
    });
    assert!(
        lines
            .iter()
            .any(|(_, line)| line == "updates: not for this copy (synthetic current_exe failure)")
    );
}

#[gpui::test]
fn a_plain_403_of_the_download_says_update_failed(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let asset = Format::Archive.asset(version("0.1.0.7"));
    let _app = started(cx, installation, &feed);
    feed.serve(&format!("/download/v0.1.0.7/{asset}"), Reply::status("403 Forbidden"));
    checked(cx);
    assert!(matches!(status(cx), UpdateStatus::Failed { .. }), "{:?}", status(cx));
}

/// How many requests went to `/latest` of `feed`.
fn checks(feed: &Feed) -> usize {
    feed.requests()
        .iter()
        .filter(|request| request.starts_with("GET /latest "))
        .count()
}

fn advance(cx: &mut TestAppContext, by: Duration) {
    cx.executor().advance_clock(by);
    cx.run_until_parked();
}

#[gpui::test]
fn the_next_check_waits_for_github_and_a_limit_that_continues_doubles_the_delay(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.5");
    let limited = Reply::status("429 Too Many Requests").with_headers("Retry-After: 120\r\n");
    feed.serve("/latest", limited);
    let _app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 1);
    let mut asked = 1;
    for delay in [150, 300, 600, 1200, 2400, 3600, 3600] {
        advance(cx, Duration::from_secs(delay - 1));
        assert_eq!(checks(&feed), asked, "nothing before {delay} s");
        assert!(cx.update(check).is_none(), "a check by hand waits too");
        advance(cx, Duration::from_secs(1));
        asked += 1;
        assert_eq!(checks(&feed), asked, "one check after {delay} s");
    }
    // a check that succeeds ends the limits in a row: the checks run each hour again
    feed.serve("/latest", Reply::status("404 Not Found"));
    advance(cx, EVERY);
    assert_eq!(checks(&feed), asked + 1);
    advance(cx, EVERY.saturating_sub(Duration::from_secs(1)));
    assert_eq!(checks(&feed), asked + 1);
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), asked + 2);
    assert_eq!(status(cx), UpdateStatus::None);
}

#[gpui::test]
fn a_rate_limited_download_holds_the_next_check_back_for_its_wait(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, bytes) = archive_case(home.path(), "0.1.0.7");
    let asset = format!("/download/v0.1.0.7/{}", Format::Archive.asset(version("0.1.0.7")));
    feed.serve(
        &asset,
        Reply::status("403 Forbidden").with_headers("X-RateLimit-Remaining: 0\r\nRetry-After: 600\r\n"),
    );
    let _app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 1);
    assert_eq!(status(cx), UpdateStatus::None, "a rate limit shows nothing");
    feed.serve(&asset, Reply::ok(bytes));
    advance(cx, Duration::from_secs(629));
    assert_eq!(checks(&feed), 1, "nothing before GitHub's wait and the margin");
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 2);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
}

#[gpui::test]
fn a_download_that_stays_rate_limited_doubles_the_delay(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let asset = format!("/download/v0.1.0.7/{}", Format::Archive.asset(version("0.1.0.7")));
    feed.serve(&asset, Reply::status("429 Too Many Requests"));
    let _app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 1);
    let mut asked = 1;
    // the check before each download finds the release: that does not end the limits in a row
    for delay in [90, 180, 360] {
        advance(cx, Duration::from_secs(delay - 1));
        assert_eq!(checks(&feed), asked, "nothing before {delay} s");
        advance(cx, Duration::from_secs(1));
        asked += 1;
        assert_eq!(checks(&feed), asked, "a check at {delay} s");
    }
    assert_eq!(status(cx), UpdateStatus::None);
}

#[test]
fn the_delay_after_a_limit_is_never_under_githubs_wait() {
    let wait = |seconds| Some(Duration::from_secs(seconds));
    assert_eq!(deferral(None, 0), NO_WAIT_GIVEN + RETRY_MARGIN);
    assert_eq!(deferral(wait(0), 2), RETRY_MARGIN * 4);
    assert_eq!(deferral(wait(3600), 0), EVERY + RETRY_MARGIN);
    assert_eq!(deferral(wait(3600), 9), EVERY + RETRY_MARGIN);
    assert_eq!(deferral(wait(600), u32::MAX), EVERY);
}

#[gpui::test]
fn a_release_found_on_a_nix_install_ends_the_limits_in_a_row(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed) = nix_case(home.path());
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    let _app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 1);
    publish_nix_release(&feed);
    advance(cx, Duration::from_secs(90));
    assert_eq!(checks(&feed), 2);
    assert!(matches!(status(cx), UpdateStatus::Manual { .. }));
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    advance(cx, EVERY);
    assert_eq!(checks(&feed), 3);
    advance(cx, Duration::from_secs(89));
    assert_eq!(checks(&feed), 3, "nothing before 90 s");
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 4, "the delay did not double");
}

#[gpui::test]
fn a_release_found_during_a_download_keeps_the_limits_in_a_row(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.7");
    let asset = format!("/download/v0.1.0.7/{}", Format::Archive.asset(version("0.1.0.7")));
    feed.serve(&asset, Reply::ok(vec![0; 10]));
    let _app = started(cx, installation, &feed);
    checked(cx);
    failed_at_its_checksum(cx);
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    checked(cx);
    cx.executor().advance_clock(NO_WAIT_GIVEN + RETRY_MARGIN);
    // the press starts a download that GitHub limits too, while the check of the same time finds the release
    feed.serve(&asset, Reply::status("429 Too Many Requests"));
    assert_eq!(cx.update(button::press), None);
    let release = cx.update(|cx| cx.global::<Flow>().release.clone());
    assert!(release.is_some());
    cx.update(|cx| found_release(Ok(release), cx));
    cx.run_until_parked();
    advance(cx, Duration::from_secs(179));
    assert!(cx.update(check).is_none(), "the delay doubled");
    advance(cx, Duration::from_secs(1));
    assert!(cx.update(check).is_some());
}

/// No request to the feed carries a credential.
fn anonymous(feed: &Feed) {
    let asked = feed.requests().join("\n").to_ascii_lowercase();
    for credential in ["authorization", "token", "cookie"] {
        assert!(!asked.contains(credential), "{credential} in {asked}");
    }
}

/// The `Date` of GitHub's answers in these tests, and the same time in seconds since the epoch.
const DATE: &str = "Wed, 21 Oct 2026 07:28:00 GMT";
const DATE_EPOCH: u64 = 1_792_567_680;

/// The check gets `limited`: no request goes to the feed and nothing shows before `wait` and the margin. Then the
/// check finds 0.1.0.7 and downloads it.
fn a_check_limited_by(limited: Reply, wait: Duration, cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, bytes) = archive_case(home.path(), "0.1.0.7");
    let asset = Format::Archive.asset(version("0.1.0.7"));
    feed.serve("/latest", limited);
    let _app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    assert_eq!(feed.requests().len(), 1);
    assert_eq!(status(cx), UpdateStatus::None, "nothing shows during the limit");
    publish(&feed, "v0.1.0.7", &asset, &bytes);
    advance(cx, (wait + RETRY_MARGIN).saturating_sub(Duration::from_secs(1)));
    assert!(cx.update(check).is_none(), "a check by hand waits too");
    assert_eq!(feed.requests().len(), 1, "no request before GitHub's wait");
    assert_eq!(status(cx), UpdateStatus::None);
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 2);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    anonymous(&feed);
}

#[gpui::test]
fn a_check_limited_with_retry_after_in_seconds_finds_the_update_after_the_wait(cx: &mut TestAppContext) {
    let limited = Reply::status("429 Too Many Requests").with_headers("Retry-After: 120\r\n");
    a_check_limited_by(limited, Duration::from_secs(120), cx);
}

#[gpui::test]
fn a_check_limited_with_retry_after_as_a_date_finds_the_update_after_the_wait(cx: &mut TestAppContext) {
    let limited = Reply::status("429 Too Many Requests").with_headers(&format!(
        "Date: {DATE}\r\nRetry-After: Wed, 21 Oct 2026 07:33:00 GMT\r\n"
    ));
    a_check_limited_by(limited, Duration::from_secs(300), cx);
}

#[gpui::test]
fn a_check_with_no_requests_left_finds_the_update_after_the_reset(cx: &mut TestAppContext) {
    let limited = Reply::status("403 Forbidden").with_headers(&format!(
        "Date: {DATE}\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\n",
        DATE_EPOCH + 600
    ));
    a_check_limited_by(limited, Duration::from_secs(600), cx);
}

#[gpui::test]
fn a_check_limited_with_no_wait_finds_the_update_after_the_default_wait(cx: &mut TestAppContext) {
    a_check_limited_by(Reply::status("429 Too Many Requests"), NO_WAIT_GIVEN, cx);
}

#[gpui::test]
fn a_check_limited_with_a_huge_wait_finds_the_update_after_the_capped_wait(cx: &mut TestAppContext) {
    let limited = Reply::status("429 Too Many Requests").with_headers("Retry-After: 86400\r\n");
    a_check_limited_by(limited, teams_update::limit::WAIT_MAX, cx);
}

#[gpui::test]
fn a_press_whose_sha256sums_is_rate_limited_waits_then_the_update_installs_as_before(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, bytes) = archive_case(home.path(), "0.1.0.7");
    let root = installation.root().to_path_buf();
    let asset = Format::Archive.asset(version("0.1.0.7"));
    feed.serve(&format!("/download/v0.1.0.7/{asset}"), Reply::ok(vec![0; 10]));
    let app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    failed_at_its_checksum(cx);
    feed.serve(&format!("/download/v0.1.0.7/{asset}"), Reply::ok(bytes.clone()));
    feed.serve(
        "/download/v0.1.0.7/SHA256SUMS",
        Reply::status("429 Too Many Requests").with_headers("Retry-After: 300\r\n"),
    );
    assert_eq!(pressed(cx), None);
    assert_eq!(status(cx), UpdateStatus::None, "nothing shows during the limit");
    let asked = feed.requests().len();
    advance(cx, Duration::from_secs(329));
    assert_eq!(pressed(cx), None);
    assert!(cx.update(check).is_none());
    assert_eq!(feed.requests().len(), asked, "no request before GitHub's wait");
    publish(&feed, "v0.1.0.7", &asset, &bytes);
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 2);
    assert_eq!(status(cx), UpdateStatus::Ready("0.1.0.7".into()));
    assert_eq!(pressed(cx), None);
    assert_eq!(fs::read_to_string(root.join(IDENTITY)).unwrap(), "0.1.0.7\n");
    assert_eq!(app.quits.get(), 1);
    anonymous(&feed);
}

#[gpui::test]
fn a_failure_between_rate_limits_starts_the_delay_again(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (installation, feed, _) = archive_case(home.path(), "0.1.0.5");
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    let _app = started_with(cx, installation, &feed, Some(Duration::from_secs(1)));
    advance(cx, Duration::from_secs(1));
    advance(cx, Duration::from_secs(90));
    assert_eq!(checks(&feed), 2);
    feed.serve("/latest", Reply::status("500 Internal Server Error"));
    advance(cx, Duration::from_secs(179));
    assert_eq!(checks(&feed), 2, "nothing before the doubled delay");
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 3, "the delay doubled");
    feed.serve("/latest", Reply::status("429 Too Many Requests"));
    advance(cx, EVERY);
    assert_eq!(checks(&feed), 4, "a failure: the next check after the usual hour");
    advance(cx, Duration::from_secs(89));
    assert_eq!(checks(&feed), 4);
    advance(cx, Duration::from_secs(1));
    assert_eq!(checks(&feed), 5, "the delay did not double");
    assert_eq!(status(cx), UpdateStatus::None);
}
