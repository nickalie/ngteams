//! A verified download an earlier run left waiting, taken up again at the next start: a quit or a restart before the
//! install doesn't make the app download the update again. It is checked again first: still newer than what runs and
//! made for the installation as it is now; a file still has its recorded digest, an unpacked tree still the release's
//! marker, version and programs. Its record lies in a folder the user can write, so the recorded digest is trusted only
//! once [`Source::confirm`] has found it in the release's `SHA256SUMS` again: until then it doesn't install.

use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::check::checksum;
use crate::install::file_sha256;
use crate::prepare::hex;
use crate::stage::Ready;
use crate::{Error, Format, Installation, Prepared, Source, Version, error};

/// What [`Installation::resume`] found.
#[derive(Debug)]
pub struct Resumed {
    /// The stages it removed: what earlier runs left, and waiting downloads not taken up.
    pub removed: usize,
    /// The download taken up, waiting for [`Source::confirm`] and then its install.
    pub prepared: Option<Prepared>,
    /// Why each waiting download not taken up was removed, fit for a log.
    pub dropped: Vec<String>,
}

impl Installation {
    /// Removes the stages an earlier run left (see [`crate::stage::cleanup`]) and takes up the newest verified download
    /// one left that is newer than `current`, made for this installation as it is now, and checked again (see the
    /// module docs); the other waiting downloads are removed. Run it once at startup, before any download of this
    /// process.
    #[must_use]
    pub fn resume(&self, current: Version) -> Resumed {
        let parent = self.stage_parent();
        let mut removed = crate::stage::cleanup(&parent);
        let mut waiting: Vec<(Option<Version>, PathBuf, Option<Ready>)> = crate::stage::waiting(&parent)
            .into_iter()
            .map(|work| {
                let ready = crate::stage::read_ready(&work);
                let version = ready.as_ref().and_then(|ready| Version::parse(&ready.version));
                (version, work, ready)
            })
            .collect();
        waiting.sort_by_key(|(version, ..)| std::cmp::Reverse(*version));
        let mut prepared = None;
        let mut dropped = Vec::new();
        for (version, work, ready) in waiting {
            let why = match (version, ready) {
                _ if prepared.is_some() => "a newer one was taken up".to_owned(),
                (Some(version), Some(ready)) => match self.take_up(&work, &parent, version, ready, current) {
                    Ok(taken) => {
                        prepared = Some(taken);
                        continue;
                    }
                    Err(error) => error.to_string(),
                },
                _ => "its record can't be read".to_owned(),
            };
            dropped.push(format!("{}: {why}", work.display()));
            if crate::stage::remove(&work).is_ok() {
                removed += 1;
            }
        }
        Resumed {
            removed,
            prepared,
            dropped,
        }
    }

    /// The download waiting in `work`, checked again and moved into a stage of this process.
    fn take_up(
        &self,
        work: &Path,
        parent: &Path,
        version: Version,
        ready: Ready,
        current: Version,
    ) -> Result<Prepared, Error> {
        self.validate()?;
        if version <= current || self.installed_version().is_some_and(|installed| version <= installed) {
            return Err(error("The waiting update isn't newer than this copy."));
        }
        let identity = self.identity()?;
        if hex(&Sha256::digest(&identity)) != ready.identity {
            return Err(error(
                "The installation changed since the waiting update was downloaded.",
            ));
        }
        verify(self.format, &work.join(&ready.candidate), &ready.sha256, version)?;
        let stage = crate::stage::create(parent)?;
        crate::stage::take_over(work, stage.path())?;
        Ok(Prepared {
            installation: self.clone(),
            candidate: stage.path().join(&ready.candidate),
            work: Some(stage),
            sha256: ready.sha256,
            identity,
            version,
            confirmed: false,
        })
    }
}

/// A waiting download's `candidate` is still the release `version` that was verified: an unpacked tree checked again
/// as after its download, a file against its verified digest.
fn verify(format: Format, candidate: &Path, sha256: &str, version: Version) -> Result<(), Error> {
    match format {
        Format::Archive => crate::prepare::validate_tree(candidate, version),
        #[cfg(target_os = "macos")]
        Format::MacApp => crate::prepare::validate_app(candidate, version),
        #[cfg(not(target_os = "macos"))]
        Format::MacApp => Err(error("The macOS app updates only on macOS.")),
        Format::AppImage | Format::Deb | Format::Rpm | Format::Pacman | Format::WindowsSetup => {
            if candidate.is_file() && file_sha256(candidate)? == sha256 {
                Ok(())
            } else {
                Err(error("The waiting update changed after it was verified."))
            }
        }
        Format::Nix(_) => Err(error(crate::NIX_UPDATES)),
    }
}

impl Source {
    /// Whether the digest `prepared` was taken up with ([`Installation::resume`]) is the one its release's
    /// `SHA256SUMS` lists, read again from the release downloads (not GitHub's rate-limited API); only then does it
    /// install. `false`: the release lists another digest or none for this asset.
    ///
    /// # Errors
    /// `SHA256SUMS` couldn't be read: [`Error::Offline`] and [`Error::RateLimited`], or what GitHub answered.
    pub fn confirm(&self, prepared: &mut Prepared) -> Result<bool, Error> {
        let version = prepared.version;
        let manifest = self.fetch(&format!("{}v{version}/SHA256SUMS", self.downloads))?;
        let manifest = String::from_utf8(manifest).map_err(|_| error("The release's SHA256SUMS isn't text."))?;
        let asset = prepared.installation.format.asset(version);
        prepared.confirmed = checksum(&manifest, &asset).is_ok_and(|listed| listed == prepared.sha256);
        Ok(prepared.confirmed)
    }
}
