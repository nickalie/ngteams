//! A verified download left by a quit, taken up again by the next start once its digest is confirmed, or removed when it
//! can't be trusted any more.

use std::fs;
use std::path::{Path, PathBuf};

use super::flows::{package_installation, package_prepared};
use super::{archive_installation, version};
use crate::fakes::{Feed, Reply, archive_bytes, publish};
use crate::{Error, Format, IDENTITY, Installation, Prepared, Source};

/// The stages under `parent`.
fn stages(parent: &Path) -> Vec<PathBuf> {
    fs::read_dir(parent)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(crate::stage::PREFIX)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `installation`'s archive of `release`, prepared from a feed of its own, which stays up for [`Source::confirm`].
fn archive_prepared(installation: &Installation, release: &str) -> (Prepared, Feed) {
    let feed = Feed::start().unwrap();
    let asset = Format::Archive.asset(version(release));
    publish(
        &feed,
        &format!("v{release}"),
        &asset,
        &archive_bytes(release, |_| {}).unwrap(),
    );
    let source = Source::local(&feed.base);
    let found = source.check(installation, version("0.1.0.5")).unwrap().unwrap();
    (source.prepare(installation, &found, |_, _| {}).unwrap(), feed)
}

/// Parks `installation`'s archive of `release`, as a quit does; its feed stays up.
fn parked(installation: &Installation, release: &str) -> Feed {
    let (prepared, feed) = archive_prepared(installation, release);
    prepared.park();
    feed
}

#[test]
fn a_download_left_by_a_quit_is_taken_up_confirmed_and_installed() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let parent = home.path().join("opt");
    let feed = parked(&installation, "0.1.0.7");
    let left = stages(&parent);
    assert_eq!(left.len(), 1, "the quit kept the download");
    let resumed = installation.resume(version("0.1.0.5"));
    assert_eq!((resumed.removed, resumed.dropped.len()), (0, 0));
    let mut prepared = resumed.prepared.unwrap();
    assert_eq!(prepared.version(), version("0.1.0.7"));
    // moved into a stage of this run
    assert!(!left[0].exists());
    assert_eq!(stages(&parent).len(), 1);
    // its recorded digest isn't trusted until the release's SHA256SUMS says it again
    let refused = prepared.install().unwrap_err();
    assert!(refused.to_string().contains("hasn't been checked"), "{refused}");
    let asked = feed.requests().len();
    assert!(Source::local(&feed.base).confirm(&mut prepared).unwrap());
    let confirming = &feed.requests()[asked..];
    assert_eq!(confirming.len(), 1);
    assert!(
        confirming[0].starts_with("GET /download/v0.1.0.7/SHA256SUMS "),
        "{confirming:?}"
    );
    prepared.install().unwrap();
    assert_eq!(
        fs::read_to_string(installation.root().join(IDENTITY)).unwrap(),
        "0.1.0.7\n"
    );
    drop(prepared);
    // the installed update's stage is never taken up again: the next start removes it
    let after = installation.resume(version("0.1.0.7"));
    assert!(after.prepared.is_none());
    assert_eq!(after.removed, 1);
    assert!(stages(&parent).is_empty());
}

#[test]
fn a_digest_the_release_doesnt_list_or_cant_be_read_is_not_confirmed() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let feed = parked(&installation, "0.1.0.7");
    let mut prepared = installation.resume(version("0.1.0.5")).prepared.unwrap();
    feed.serve(
        "/download/v0.1.0.7/SHA256SUMS",
        Reply::ok(format!(
            "{}  {}\n",
            "0".repeat(64),
            Format::Archive.asset(version("0.1.0.7"))
        )),
    );
    let source = Source::local(&feed.base);
    assert!(!source.confirm(&mut prepared).unwrap());
    assert!(prepared.install().is_err(), "still unconfirmed");
    // no line for the asset at all
    feed.serve("/download/v0.1.0.7/SHA256SUMS", Reply::ok(String::new()));
    assert!(!source.confirm(&mut prepared).unwrap());
    feed.serve(
        "/download/v0.1.0.7/SHA256SUMS",
        Reply::status("503 Service Unavailable"),
    );
    assert!(source.confirm(&mut prepared).unwrap_err().to_string().contains("503"));
    feed.serve("/download/v0.1.0.7/SHA256SUMS", Reply::status("429 Too Many Requests"));
    assert!(matches!(source.confirm(&mut prepared), Err(Error::RateLimited { .. })));
    drop(feed);
    assert!(matches!(source.confirm(&mut prepared), Err(Error::Offline)));
    // unconfirmed, it is parked again for the next start
    prepared.park();
    assert!(installation.resume(version("0.1.0.5")).prepared.is_some());
}

#[test]
fn a_download_dropped_without_a_quit_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let (prepared, _feed) = archive_prepared(&installation, "0.1.0.7");
    drop(prepared);
    assert!(stages(&home.path().join("opt")).is_empty());
    let resumed = installation.resume(version("0.1.0.5"));
    assert!(resumed.prepared.is_none());
    assert_eq!(resumed.removed, 0);
}

#[test]
fn of_two_waiting_downloads_the_newest_is_taken_up() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let _older = parked(&installation, "0.1.0.6");
    let _newer = parked(&installation, "0.1.0.7");
    let resumed = installation.resume(version("0.1.0.5"));
    assert_eq!(resumed.prepared.unwrap().version(), version("0.1.0.7"));
    assert_eq!(resumed.removed, 1);
    assert!(
        resumed.dropped[0].contains("a newer one was taken up"),
        "{:?}",
        resumed.dropped
    );
}

#[test]
fn a_waiting_package_changed_since_it_was_verified_is_removed() {
    let home = tempfile::tempdir().unwrap();
    let installation = package_installation(home.path(), Format::Pacman, "exit 1");
    let (prepared, _feed) = package_prepared(&installation);
    let candidate = prepared.candidate.clone();
    prepared.park();
    fs::write(&candidate, "replaced while the app was closed").unwrap();
    let resumed = installation.resume(version("0.1.0.5"));
    assert!(resumed.prepared.is_none());
    assert_eq!(resumed.removed, 1);
    assert!(
        resumed.dropped[0].contains("changed after it was verified"),
        "{:?}",
        resumed.dropped
    );
    assert!(stages(&home.path().join("data/updates")).is_empty());
}

#[test]
fn a_package_planted_with_its_own_record_is_never_confirmed() {
    let home = tempfile::tempdir().unwrap();
    let installation = package_installation(home.path(), Format::Pacman, "exit 1");
    let (prepared, feed) = package_prepared(&installation);
    let candidate = prepared.candidate.clone();
    let stage = candidate.parent().unwrap().to_path_buf();
    prepared.park();
    // another program of the user's swaps the package and rewrites the record to match it
    fs::write(&candidate, "planted package").unwrap();
    let mut ready = crate::stage::read_ready(&stage).unwrap();
    ready.sha256 = crate::install::file_sha256(&candidate).unwrap();
    crate::stage::mark_ready(&stage, &ready).unwrap();
    let mut taken = installation.resume(version("0.1.0.5")).prepared.unwrap();
    assert!(!Source::local(&feed.base).confirm(&mut taken).unwrap());
    assert!(taken.install().unwrap_err().to_string().contains("hasn't been checked"));
}

#[test]
fn a_waiting_package_is_taken_up_with_its_verified_digest() {
    let home = tempfile::tempdir().unwrap();
    let installation = package_installation(home.path(), Format::Pacman, "exit 1");
    let (prepared, feed) = package_prepared(&installation);
    let sha256 = prepared.sha256.clone();
    prepared.park();
    let mut taken = installation.resume(version("0.1.0.5")).prepared.unwrap();
    assert_eq!(taken.version(), version("0.1.0.6"));
    assert_eq!(taken.sha256, sha256);
    assert_eq!(fs::read(&taken.candidate).unwrap(), b"package bytes");
    assert!(Source::local(&feed.base).confirm(&mut taken).unwrap());
}

#[test]
fn a_waiting_download_no_newer_or_for_a_changed_installation_is_removed() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let parent = home.path().join("opt");
    let _feed = parked(&installation, "0.1.0.7");
    // this copy runs the release already
    let resumed = installation.resume(version("0.1.0.7"));
    assert!(resumed.prepared.is_none());
    assert_eq!(resumed.removed, 1);
    let _feed = parked(&installation, "0.1.0.7");
    // something else updated the installation meanwhile
    fs::write(installation.root().join(IDENTITY), "0.1.0.6\n").unwrap();
    let resumed = installation.resume(version("0.1.0.5"));
    assert!(resumed.prepared.is_none());
    assert_eq!(resumed.removed, 1);
    assert!(
        resumed.dropped[0].contains("installation changed"),
        "{:?}",
        resumed.dropped
    );
    assert!(stages(&parent).is_empty());
}

#[test]
fn a_waiting_download_another_running_app_holds_is_left_alone() {
    let home = tempfile::tempdir().unwrap();
    let installation = archive_installation(home.path(), "0.1.0.5");
    let parent = home.path().join("opt");
    let _feed = parked(&installation, "0.1.0.7");
    let [stage] = stages(&parent).try_into().unwrap();
    // pid 1 always runs
    fs::write(stage.join("owner"), "1").unwrap();
    let resumed = installation.resume(version("0.1.0.5"));
    assert!(resumed.prepared.is_none());
    assert_eq!(resumed.removed, 0);
    assert!(stage.join(crate::stage::READY).is_file());
}

#[test]
fn a_record_whose_candidate_leaves_its_stage_is_refused() {
    let work = tempfile::tempdir().unwrap();
    for candidate in ["../outside", "/etc/passwd", "", "unpacked/../../x"] {
        let ready = crate::stage::Ready {
            version: "0.1.0.7".into(),
            candidate: candidate.into(),
            sha256: "00".into(),
            identity: "00".into(),
        };
        crate::stage::mark_ready(work.path(), &ready).unwrap();
        assert!(crate::stage::read_ready(work.path()).is_none(), "{candidate:?}");
    }
    fs::write(work.path().join(crate::stage::READY), "not json").unwrap();
    assert!(crate::stage::read_ready(work.path()).is_none());
}
