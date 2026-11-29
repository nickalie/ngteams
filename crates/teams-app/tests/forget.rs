//! A forget of one account, with made-up identities and an in-memory secret store: refused while its engine lock is
//! held, then its items, its region and its entry go, and the other accounts stay.

use std::fs;

use teams_app::accounts::{AccountFiles, PersonalAccount, PersonalPaths};
use teams_app::forget::{ForgetError, Forgot, StoreFile, forget, forget_with};
use teams_auth::authz::{skypetoken_expiry_key, skypetoken_key};
use teams_auth::refresh::refresh_token_key;
use teams_auth::secrets::{MemorySecretStore, Secret, SecretKey, SecretStore as _};
use teams_store::{EngineLock, PictureCache, StoreError};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const TENANT: &str = "00000000-0000-4000-8000-000000000001";
const OID: &str = "00000000-0000-4000-8000-00000000000a";
const OTHER_OID: &str = "00000000-0000-4000-8000-00000000000b";
const UPN: &str = "someone@example.test";
const OTHER_UPN: &str = "other@example.test";

fn files_in(dir: &tempfile::TempDir) -> AccountFiles {
    AccountFiles::new(PersonalPaths::new(dir.path().join("config"), dir.path().join("data")))
}

fn keys(id: &str) -> [SecretKey; 3] {
    [refresh_token_key(id), skypetoken_key(id), skypetoken_expiry_key(id)]
}

/// `upn` signed in as `oid`: its entry, its region and its three items.
async fn signed_in(
    files: &AccountFiles,
    upn: &str,
    oid: &str,
    secrets: &MemorySecretStore,
) -> TestResult<PersonalAccount> {
    let account = PersonalAccount::new(upn, oid, TENANT)?;
    account.save(&files.paths)?;
    let region = files.paths.region_file(&account).ok_or("no region file")?;
    fs::create_dir_all(region.parent().ok_or("no region dir")?)?;
    fs::write(&region, "{}")?;
    for key in keys(upn) {
        secrets.put(&key, &Secret::new("made-up")).await?;
    }
    Ok(account)
}

#[tokio::test]
async fn a_forget_is_refused_while_the_engine_lock_is_held_then_takes_one_account_and_keeps_the_other() -> TestResult {
    let dir = tempfile::tempdir()?;
    let files = files_in(&dir);
    let secrets = MemorySecretStore::new();
    let one = signed_in(&files, UPN, OID, &secrets).await?;
    let other = signed_in(&files, OTHER_UPN, OTHER_OID, &secrets).await?;
    let store = files.paths.store_file(&one).ok_or("no store file")?;
    fs::create_dir_all(store.parent().ok_or("no store dir")?)?;

    let lock = EngineLock::hold(&store)?;
    let refused = forget(&files, UPN, &secrets).await;
    assert!(
        matches!(&refused, Err(ForgetError::Running { upn, .. }) if upn == UPN),
        "{refused:?}"
    );
    assert!(secrets.get(&refresh_token_key(UPN)).await?.is_some());
    drop(lock);

    assert_eq!(
        forget(&files, "SOMEONE@example.test", &secrets).await?,
        Forgot::Account {
            upn: UPN.to_owned(),
            store: Some(store),
        }
    );
    for key in keys(UPN) {
        assert!(secrets.get(&key).await?.is_none(), "{key:?}");
    }
    for key in keys(OTHER_UPN) {
        assert!(secrets.get(&key).await?.is_some(), "{key:?}");
    }
    assert!(!files.paths.region_file(&one).ok_or("no region file")?.exists());
    assert_eq!(files.accounts()?, vec![other]);
    assert_eq!(forget(&files, UPN, &secrets).await?, Forgot::Nothing);
    Ok(())
}

#[tokio::test]
async fn a_pending_account_goes_without_a_lock_and_a_region_that_will_not_go_keeps_the_entry() -> TestResult {
    let dir = tempfile::tempdir()?;
    let files = files_in(&dir);
    let secrets = MemorySecretStore::new();
    files.ask_for("pending@example.test")?;
    assert_eq!(
        forget(&files, "pending@example.test", &secrets).await?,
        Forgot::Account {
            upn: "pending@example.test".to_owned(),
            store: None,
        }
    );

    let one = signed_in(&files, UPN, OID, &secrets).await?;
    let region = files.paths.region_file(&one).ok_or("no region file")?;
    fs::remove_file(&region)?;
    fs::create_dir_all(region.join("kept"))?;
    let failed = forget(&files, UPN, &secrets).await;
    assert!(
        matches!(&failed, Err(ForgetError::Remove { path, .. }) if *path == region),
        "{failed:?}"
    );
    assert_eq!(files.accounts()?, vec![one]);

    fs::remove_dir_all(&region)?;
    assert!(matches!(forget(&files, UPN, &secrets).await?, Forgot::Account { .. }));
    assert!(files.accounts()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_forget_that_deletes_the_store_takes_its_side_files_and_picture_cache_and_keeps_the_other_store() -> TestResult
{
    let dir = tempfile::tempdir()?;
    let files = files_in(&dir);
    let secrets = MemorySecretStore::new();
    let mut stores = Vec::new();
    for (upn, oid) in [(UPN, OID), (OTHER_UPN, OTHER_OID)] {
        let account = signed_in(&files, upn, oid, &secrets).await?;
        let store = files.paths.store_file(&account).ok_or("no store file")?;
        fs::create_dir_all(store.parent().ok_or("no store dir")?)?;
        let cache = PictureCache::file_beside(&store);
        fs::create_dir_all(cache.parent().ok_or("no cache dir")?)?;
        let parts: Vec<_> = [&store, &cache]
            .into_iter()
            .flat_map(|file| {
                ["", "-wal", "-shm", "-journal"].map(|suffix| {
                    let mut part = file.clone().into_os_string();
                    part.push(suffix);
                    std::path::PathBuf::from(part)
                })
            })
            .collect();
        for part in &parts {
            fs::write(part, "made-up")?;
        }
        stores.push(parts);
    }

    assert_eq!(
        forget_with(&files, UPN, &secrets, StoreFile::Delete).await?,
        Forgot::Account {
            upn: UPN.to_owned(),
            store: None,
        }
    );
    assert!(stores[0].iter().all(|part| !part.exists()), "{:?}", stores[0]);
    let first_cache_dir = stores[0][4].parent().ok_or("no cache dir")?;
    assert!(!first_cache_dir.exists(), "{}", first_cache_dir.display());
    assert!(stores[1].iter().all(|part| part.is_file()), "{:?}", stores[1]);
    assert_eq!(files.accounts()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_store_part_that_will_not_go_keeps_the_entry() -> TestResult {
    let dir = tempfile::tempdir()?;
    let files = files_in(&dir);
    let secrets = MemorySecretStore::new();
    let one = signed_in(&files, UPN, OID, &secrets).await?;
    let store = files.paths.store_file(&one).ok_or("no store file")?;
    let mut wal = store.clone().into_os_string();
    wal.push("-wal");
    let wal = std::path::PathBuf::from(wal);
    fs::create_dir_all(wal.join("kept"))?;
    let failed = forget_with(&files, UPN, &secrets, StoreFile::Delete).await;
    assert!(
        matches!(&failed, Err(ForgetError::Store(StoreError::File { path, .. })) if *path == wal),
        "{failed:?}"
    );
    assert_eq!(files.accounts()?, vec![one]);
    Ok(())
}
