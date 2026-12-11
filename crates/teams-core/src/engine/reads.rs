//! The views' store reads, answered on a thread of their own over a connection of their own to the account's store
//! (WAL lets it read beside the engine's writes). Every [`Query`] but the translations' goes there, and the stored
//! answer of a person, the teams and the chat listing: none of them waits for the engine's loop, which may be busy
//! for seconds (a catch-up's writes, the search backfill, a sync) while the window builds its chat list from hundreds
//! of these reads.
//!
//! The loop still gets a person, the teams and the listing asked ([`EngineRequests::person`]), its answer going
//! nowhere: it starts the lookup of a profile that is missing or old, or the teams' read, as when it answers them.
//!
//! The thread stops when the engine is told to (its owner's shutdown or drop), after the reads asked before, and the
//! engine's thread waits for it as it ends ([`ReadsThread`]): a read asked from then on answers
//! [`EngineError::Stopped`](super::EngineError::Stopped), as every request does once the engine stopped.
//!
//! [`EngineRequests::person`]: super::EngineRequests::person

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, mpsc};

use teams_store::Store;

use super::{Query, Responder, inbox};
use crate::Person;
use crate::profiles;
use crate::teams::ChatListing;
use teams_store::Team;

/// One read for the thread.
pub(super) enum Read {
    Query(Query),
    Person(String, Responder<Person>),
    Teams(Responder<Option<Vec<Team>>>),
    ChatListing(Responder<ChatListing>),
    /// The engine stopped: the thread ends, its connection closed.
    Stop,
}

/// The reads' thread, as the request handles reach it.
#[derive(Clone, Debug)]
pub(super) struct Reads(mpsc::Sender<Read>);

impl Reads {
    /// Opens the reads' connection to the store at `path` and starts their thread, which answers as `me` (whose unread
    /// counts and reactions they are) on `cloud`, with the names the client knew (`known`). `None` when the connection
    /// can't be opened or the thread can't start: the loop answers the reads then, as it did before.
    pub(super) fn start(
        path: &Path,
        me: Arc<str>,
        cloud: teams_proto::Cloud,
        known: HashMap<String, String>,
        waits: profiles::Waits,
    ) -> Option<(Self, ReadsThread)> {
        let store = match Store::open(path) {
            Ok(store) => store,
            Err(error) => {
                log::warn!("the store reads' own connection didn't open ({error}): the engine's loop answers them");
                return None;
            }
        };
        let (sender, received) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("teams-reads".to_owned())
            .spawn(move || {
                // every request handle gone, or the engine stopped: the store closes with the thread
                while let Ok(read) = received.recv() {
                    if !answer(&cloud, &me, &known, &waits, &store, read) {
                        break;
                    }
                }
            });
        match started {
            Ok(thread) => {
                let reads = Self(sender);
                let joined = ReadsThread {
                    reads: reads.clone(),
                    thread: Some(thread),
                };
                Some((reads, joined))
            }
            Err(error) => {
                log::warn!("the store reads' thread didn't start ({error}): the engine's loop answers them");
                None
            }
        }
    }

    /// Hands `read` to the thread; one the stopped thread no longer takes is dropped, its reply
    /// [`EngineError::Stopped`](super::EngineError::Stopped).
    pub(super) fn ask(&self, read: Read) {
        let _ = self.0.send(read);
    }
}

/// The reads' thread, held by the engine's thread: dropped (the engine's run over, or unwinding from a panic), it stops
/// the thread once the reads asked before are answered, and waits for it, so its store is closed before the engine's
/// lock goes.
pub(super) struct ReadsThread {
    reads: Reads,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for ReadsThread {
    fn drop(&mut self) {
        let _ = self.reads.0.send(Read::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Answers `read` from `store`; `false` for [`Read::Stop`].
fn answer(
    cloud: &teams_proto::Cloud,
    me: &str,
    known: &HashMap<String, String>,
    waits: &profiles::Waits,
    store: &Store,
    read: Read,
) -> bool {
    match read {
        Read::Query(query) => inbox::answer(cloud, me, store, query),
        Read::Person(mri, reply) => {
            let _ = reply.send(inbox::stored_person(store, &mri, known, waits));
        }
        Read::Teams(reply) => {
            let _ = reply.send(inbox::stored_teams(store));
        }
        Read::ChatListing(reply) => {
            let _ = reply.send(inbox::stored_listing(store));
        }
        Read::Stop => return false,
    }
    true
}
