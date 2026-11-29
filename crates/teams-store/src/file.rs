//! The store file is the account's chat history: private to the user from the moment it exists. SQLite gives its
//! `-wal` and `-shm` files the main file's mode on Unix. On Windows they inherit the directory's private ACL; both
//! the directory and the database are restricted before SQLite opens them. Existing side files are tightened too.
//!
//! None of these files is ever opened here once it exists: SQLite's locks are POSIX locks, which belong to the process,
//! and closing any descriptor of a file drops all of them, so a check that opened and closed the file would take the
//! locks of another store open on it in this process (its read lock and its hold on the `-shm`). Modes are read and
//! set by path, and the file is created only when missing, under the open lock (`runs::open_lock`), before SQLite has
//! it open anywhere.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::StoreError;
use teams_platform::private::{self, Open};

/// The files SQLite keeps next to the database.
pub(crate) const SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

fn failed(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError {
    let path = path.to_owned();
    move |source| StoreError::File { path, source }
}

/// Creates `dir` (and the directories above it) with mode `0700` when missing.
pub(crate) fn private_dir(dir: &Path) -> Result<(), StoreError> {
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    private::create_dir_all(dir).map_err(failed(dir))?;
    private::restrict_dir(dir).map_err(failed(dir))
}

/// Creates the store's directory (`0700`) and file (`0600`) when missing, and tightens an existing file (or side file)
/// that others can read or write. Called under the open lock.
pub(crate) fn prepare(path: &Path) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        private_dir(parent)?;
    }
    let created = private::open(path, Open::NewReadWrite);
    match created {
        // a new file: no connection has it open yet, so closing it here drops nobody's locks
        Ok(file) => drop(file),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => tighten(path).map_err(failed(path))?,
        Err(error) => return Err(failed(path)(error)),
    }
    for suffix in SIDE_FILES {
        let side = side_file(path, suffix);
        match tighten(&side) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(&side)(error)),
            _ => {}
        }
    }
    Ok(())
}

/// Takes away the group's and others' access to the file at `path`, by path (see the module docs). Anything but a
/// regular file there (a directory, or a link to one) is refused with its mode left as it was: `0600` on a directory
/// would take away its owner's traversal, and SQLite can't use it as a store anyway.
fn tighten(path: &Path) -> std::io::Result<()> {
    private::restrict_file(path)
}

/// Deletes the store at `store` with its side files, then its picture cache ([`crate::PictureCache::file_beside`])
/// with its side files and the cache's directory when empty. What is not there is skipped; `<store>-runs/` stays.
/// Call it only while the account's engine lock is held, so no engine has the store open.
///
/// # Errors
/// [`StoreError::File`] for a file that is there and can't be deleted.
pub fn remove_files(store: &Path) -> Result<(), StoreError> {
    remove_with_sides(store)?;
    let cache = crate::PictureCache::file_beside(store);
    remove_with_sides(&cache)?;
    if let Some(dir) = cache.parent() {
        match std::fs::remove_dir(dir) {
            Err(error) if !matches!(error.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => {
                return Err(failed(dir)(error));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Deletes the database at `path` and its side files, skipping what is not there.
pub(crate) fn remove_with_sides(path: &Path) -> Result<(), StoreError> {
    let sides = SIDE_FILES.map(|suffix| side_file(path, suffix));
    for gone in std::iter::once(path.to_path_buf()).chain(sides) {
        match std::fs::remove_file(&gone) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(&gone)(error)),
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn side_file(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invalid_file_name_is_refused_before_sqlite_opens_it() {
        let path = Path::new("invalid\0store.sqlite");
        let error = prepare(path).unwrap_err();
        assert!(matches!(error, StoreError::File { path: failed, .. } if failed == path));
    }

    #[test]
    fn removing_files_that_are_not_there_is_no_error() {
        let dir = tempfile::tempdir().unwrap();
        remove_files(&dir.path().join("store.sqlite")).unwrap();
    }

    #[test]
    fn a_cache_directory_with_other_files_stays_and_the_runs_stay() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store.sqlite");
        let cache = crate::PictureCache::file_beside(&store);
        let cache_dir = cache.parent().unwrap();
        let runs = side_file(&store, "-runs");
        std::fs::create_dir_all(cache_dir).unwrap();
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(&store, "made-up").unwrap();
        std::fs::write(&cache, "made-up").unwrap();
        std::fs::write(cache_dir.join("other"), "made-up").unwrap();
        remove_files(&store).unwrap();
        assert!(!store.exists() && !cache.exists());
        assert!(cache_dir.join("other").is_file() && runs.is_dir());
    }

    #[test]
    fn a_cache_file_that_will_not_go_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store.sqlite");
        let cache = crate::PictureCache::file_beside(&store);
        std::fs::create_dir_all(cache.join("kept")).unwrap();
        let error = remove_files(&store).unwrap_err();
        assert!(matches!(error, StoreError::File { path, .. } if path == cache));
    }

    #[cfg(unix)]
    #[test]
    fn a_cache_path_that_is_a_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store.sqlite");
        let cache_dir = side_file(&store, "-cache");
        std::fs::write(&cache_dir, "made-up").unwrap();
        let error = remove_files(&store).unwrap_err();
        assert!(matches!(error, StoreError::File { .. }), "{error:?}");
    }
}
