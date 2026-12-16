//! The loop thread: PipeWire's main loop over the connection, the streams the devices asked for, the devices the
//! server holds ([`listing`](super::listing)), and the user's choice of each kind.
//!
//! **A server that goes away and comes back** ([`Start::reconnect`]): the loop outlives its connection
//! ([`Session`]). It dials the server again on a growing pause ([`REDIAL_FIRST`] to [`REDIAL_MOST`]: each dial may
//! start a socket-activated service, which systemd gives up on when it starts too often), and at once for a device
//! that asks to open, which fails after [`AWAY_WAIT`] at most. The open devices keep their queues for
//! [`RESUME_WAIT`]: their streams are made again once the server is back, so a restart is only a gap in a call's
//! media; after it they close. A server on its way down may end the streams before the connection, so a stream that
//! ended closes its device only after [`ENDED_WAIT`]. A connection taken from a portal ends with its server.
//!
//! **A server that isn't there yet**: the same connection starts without a server ([`Start::fd`] `None`), or loses
//! it before the devices are listed, and dials on the same pause until the server comes. Until then nothing is listed
//! ([`Listing::listed`]), and the start reports [`Started::Away`].
//!
//! **A device moved** ([`Command::Choose`]): every open stream of that kind gets a pending replacement asking for the
//! new choice; the loop swaps them ([`SWAP_EVERY`]) once the replacement streams (the session manager linked it), or
//! after [`SWAP_WAIT`] at the latest, retiring the old one; a replacement that ends before then is dropped and the old
//! one kept. So the device's queue stays open throughout and the media goes on (see [`streams`](super::streams)).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use pipewire::context::ContextRc;
use pipewire::core::{CoreRc, PW_ID_CORE};
use pipewire::main_loop::{MainLoopRc, MainLoopWeak};
use pipewire::properties::PropertiesBox;
use pipewire::registry::RegistryRc;

use super::listing::{self, Listing};
use super::streams::{self, Gate, Target};
use crate::devices::catalog::{Choices, DeviceKind, DeviceList};
use crate::devices::{AudioFrame, VideoFrame};
use crate::queue::Queue;

/// How often the loop looks for replacements to swap in.
const SWAP_EVERY: Duration = Duration::from_millis(20);
/// How long a replacement gets to be linked before it is swapped in anyway.
const SWAP_WAIT: Duration = Duration::from_secs(1);
/// The pause before the first dial of a server that went away; it doubles up to [`REDIAL_MOST`].
const REDIAL_FIRST: Duration = Duration::from_millis(500);
const REDIAL_MOST: Duration = Duration::from_secs(3);
/// How long a server dialled gets to list its devices.
const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// How long a device that asks to open waits for a server that is away.
const AWAY_WAIT: Duration = Duration::from_millis(800);
/// How long the open devices wait for a server that went away before they close.
const RESUME_WAIT: Duration = Duration::from_secs(10);
/// How long an ended stream's device waits for the connection's end before it closes.
const ENDED_WAIT: Duration = Duration::from_millis(500);

/// The device side's way into the loop thread.
pub(super) enum Command {
    Microphone {
        id: u64,
        frames: Queue<AudioFrame>,
        ready: mpsc::Sender<Result<(), String>>,
    },
    Speaker {
        id: u64,
        queue: Queue<f32>,
        ready: mpsc::Sender<Result<(), String>>,
    },
    Camera {
        id: u64,
        frames: Queue<VideoFrame>,
        ready: mpsc::Sender<Result<(), String>>,
    },
    /// A shared screen's stream, to the node `node` the screen-cast portal named: no device choice moves it.
    Screen {
        id: u64,
        node: u32,
        frames: Queue<VideoFrame>,
        ready: mpsc::Sender<Result<(), String>>,
    },
    /// Use `name` for `kind` from now on (`None`: the system's default), moving the open streams of that kind.
    Choose {
        kind: DeviceKind,
        name: Option<String>,
    },
    Close(u64),
    Quit,
}

/// Makes a device's stream again, asking for another target.
type Make = Box<dyn Fn(&CoreRc, Target<'_>, Rc<Gate>) -> Result<Box<dyn Any>, String>>;

/// A stream and its gate.
struct Held {
    gate: Rc<Gate>,
    _open: Box<dyn Any>,
}

impl Held {
    /// Drops the stream as replaced: it feeds nothing on its way out.
    fn retire(self) {
        self.gate.retire();
    }
}

/// A device that asked to open: how its stream is made, how its queue is closed, and who waits for it. A shared
/// screen's is of no kind (no choice moves it).
struct Request {
    id: u64,
    kind: Option<DeviceKind>,
    make: Make,
    close: Box<dyn Fn()>,
    ready: mpsc::Sender<Result<(), String>>,
}

/// An open device's stream (none while the server is away), and its replacement while one is being linked. The
/// device's queue closes with it.
struct Entry {
    kind: Option<DeviceKind>,
    make: Make,
    close: Box<dyn Fn()>,
    live: Option<Held>,
    ended: Option<Instant>,
    pending: Option<(Held, Instant)>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        (self.close)();
    }
}

impl Entry {
    /// Makes the device's stream, live from the start.
    fn open(&mut self, core: &CoreRc, choices: &Choices) -> Result<(), String> {
        let gate = Gate::live();
        let target = self.kind.and_then(|kind| choices.get(kind));
        let open = (self.make)(core, target, Rc::clone(&gate))?;
        self.live = Some(Held { gate, _open: open });
        self.ended = None;
        Ok(())
    }

    /// Makes a replacement asking for `target` (a replacement already waiting is retired).
    fn replace(&mut self, core: &CoreRc, target: Target<'_>) {
        let gate = Gate::pending();
        // a replacement that can't be made leaves the device where it is
        if let Ok(open) = (self.make)(core, target, Rc::clone(&gate))
            && let Some((old, _)) = self.pending.replace((Held { gate, _open: open }, Instant::now()))
        {
            old.retire();
        }
    }

    /// Swaps the replacement in once it streamed or waited long enough; drops it if it ended first.
    fn swap(&mut self, now: Instant) {
        let Some((pending, since)) = self.pending.take() else {
            return;
        };
        if pending.gate.has_ended() {
            pending.retire();
        } else if pending.gate.has_streamed() || now.duration_since(since) >= SWAP_WAIT {
            pending.gate.go_live();
            if let Some(old) = self.live.replace(pending) {
                old.retire();
            }
        } else {
            self.pending = Some((pending, since));
        }
    }

    /// Whether the device's stream ended `wait` ago or longer, and nothing replaced it.
    fn is_over(&mut self, now: Instant, wait: Duration) -> bool {
        if self.live.as_ref().is_some_and(|live| live.gate.has_ended()) {
            now.duration_since(*self.ended.get_or_insert(now)) >= wait
        } else {
            self.ended = None;
            false
        }
    }

    /// Drops the streams of a server that went away; the queue stays open.
    fn suspend(&mut self) {
        self.pending = None;
        self.live = None;
        self.ended = None;
    }
}

/// What the loop stops for: libpipewire's objects must not go within their own callbacks. A later one outranks an
/// earlier one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// Connect to the server that is away.
    Dial,
    /// The server listed its devices.
    Ready,
    /// The connection ended, or the server didn't answer on it.
    Lost,
    Quit,
}

struct Turns {
    next: Cell<Option<Turn>>,
    main_loop: MainLoopWeak,
}

impl Turns {
    fn ask(&self, turn: Turn) {
        self.next.set(self.next.get().max(Some(turn)));
        if let Some(main_loop) = self.main_loop.upgrade() {
            main_loop.quit();
        }
    }
}

/// Where the connection stands.
enum Server {
    Dialled { since: Instant },
    Up(CoreRc),
    Away { redial: Instant },
}

/// Everything the loop thread's commands act on.
struct State {
    server: Server,
    entries: HashMap<u64, Entry>,
    choices: Choices,
    /// The devices that asked to open while the server was away.
    waiting: Vec<(Request, Instant)>,
    /// When the server went away, until it is back.
    away: Option<Instant>,
    /// The pause before the dial after the next.
    pause: Duration,
    ended_wait: Duration,
}

type Shared = Rc<RefCell<State>>;

fn away(why: &str) -> String {
    format!("the server is away: {why}")
}

impl State {
    fn new(choices: Choices, ended_wait: Duration) -> Self {
        Self {
            server: Server::Dialled { since: Instant::now() },
            entries: HashMap::new(),
            choices,
            waiting: Vec::new(),
            away: None,
            pause: REDIAL_FIRST,
            ended_wait,
        }
    }

    /// Opens the device `request` asks for on `core`.
    fn admit(&mut self, core: &CoreRc, request: Request) {
        let Request {
            id,
            kind,
            make,
            close,
            ready,
        } = request;
        let mut entry = Entry {
            kind,
            make,
            close,
            live: None,
            ended: None,
            pending: None,
        };
        let opened = entry.open(core, &self.choices);
        if opened.is_ok() {
            self.entries.insert(id, entry);
        }
        let _ = ready.send(opened);
    }

    /// The server is back (or there for the first time): the open devices' streams are made again, then those asked
    /// for meanwhile.
    fn resume(&mut self, core: &CoreRc) {
        self.server = Server::Up(core.clone());
        self.away = None;
        self.pause = REDIAL_FIRST;
        let choices = &self.choices;
        self.entries.retain(|_, entry| entry.open(core, choices).is_ok());
        for (request, _) in std::mem::take(&mut self.waiting) {
            self.admit(core, request);
        }
    }

    /// The server went away, or didn't answer its dial.
    fn lose(&mut self, now: Instant) {
        for entry in self.entries.values_mut() {
            entry.suspend();
        }
        self.away.get_or_insert(now);
        self.put_off(now);
    }

    /// Puts the next dial off by the growing pause.
    fn put_off(&mut self, now: Instant) {
        self.server = Server::Away {
            redial: now + self.pause,
        };
        self.pause = (self.pause * 2).min(REDIAL_MOST);
    }

    /// Fails the opens that wait for the server.
    fn refuse(&mut self, why: &str) {
        for (request, _) in self.waiting.drain(..) {
            let _ = request.ready.send(Err(away(why)));
        }
    }

    /// The timer's work: replacements swapped in, devices that are over closed, and the waits for the server; what
    /// the loop must stop for, if anything.
    fn tick(&mut self, now: Instant) -> Option<Turn> {
        let wait = self.ended_wait;
        self.entries.retain(|_, entry| {
            entry.swap(now);
            !entry.is_over(now, wait)
        });
        self.waiting.retain(|(request, since)| {
            let waits = now.duration_since(*since) < AWAY_WAIT;
            if !waits {
                let _ = request.ready.send(Err(away("it doesn't answer")));
            }
            waits
        });
        if self.away.is_some_and(|since| now.duration_since(since) >= RESUME_WAIT) && !self.entries.is_empty() {
            log::warn!("the PipeWire server didn't come back within {RESUME_WAIT:?}: the open devices close");
            self.entries.clear();
        }
        match self.server {
            Server::Dialled { since } if now.duration_since(since) >= ANSWER_WAIT => Some(Turn::Lost),
            Server::Away { redial } if now >= redial => Some(Turn::Dial),
            _ => None,
        }
    }
}

/// Why a connection ended before its first listing: [`Turn::Lost`] comes from the server's error or from the tick's
/// [`ANSWER_WAIT`].
const UNLISTED: &str = "the server went away or didn't answer before it listed its devices";

/// A new connection to the server, with the client config it takes; or why there is none.
pub(super) type Reconnect = Box<dyn Fn() -> Result<(OwnedFd, Option<PathBuf>), String> + Send>;

/// How the loop thread's start went.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Started {
    /// The server listed its devices.
    Listed,
    /// The server isn't there, or went away or didn't answer before it listed its devices: the loop dials it again.
    Away,
    /// The loop couldn't start, or a connection that isn't made again ended: why.
    Failed(String),
}

/// What the loop thread starts with.
pub(super) struct Start {
    /// The connection to the server; `None`: the server isn't there yet (only with [`Start::reconnect`]).
    pub fd: Option<OwnedFd>,
    pub client_conf: Option<PathBuf>,
    pub commands: pipewire::channel::Receiver<Command>,
    pub listing: Arc<Listing>,
    pub choices: Choices,
    /// Set for the connection that carries the microphone and speaker: it outlives a server that goes away, and its
    /// loop thread goes real-time ([`go_realtime`]), as its callbacks must meet the audio graph's deadline. The
    /// camera-portal and screen-cast connections only copy video frames, which must not run ahead of everything else
    /// on a core, and their servers are reached only through the portal.
    pub reconnect: Option<Reconnect>,
}

/// Runs the loop until [`Command::Quit`], or the server's fatal error on a connection that isn't made again; reports
/// on `started` once the devices are listed, or why they weren't.
pub(super) fn run(start: Start, started: &mpsc::Sender<Started>) {
    if let Err(error) = serve(start, started) {
        let _ = started.send(Started::Failed(error));
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// The real-time priority the loop thread asks for: below the PipeWire server's own data thread (88).
const LOOP_PRIORITY: i32 = 70;

/// Makes the calling (loop) thread real-time: the audio streams' process callbacks run on it, and at normal priority
/// a busy machine made them miss the graph's deadline, so the far end's voice choked. FIFO 70 outranks the normal
/// load and libwebrtc's normal-priority task queues (FIFO 49); libwebrtc's high-priority queues (FIFO 98, video
/// decoding) and the server's data thread (88 by default) still outrank it. Without the right (no `rtprio` limit)
/// the thread stays as it was.
fn go_realtime() {
    let param = libc::sched_param {
        sched_priority: LOOP_PRIORITY,
    };
    // SAFETY: `param` is a valid `sched_param` for the call's duration; pid 0 is the calling thread.
    if unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &raw const param) } != 0 {
        log::info!(
            "the PipeWire loop thread stays at normal priority: {}",
            std::io::Error::last_os_error()
        );
    }
}

/// One connection and what listens on it; the listeners go first.
struct Link {
    _core_listener: pipewire::core::Listener,
    _watching: listing::Watching,
    _registry: RegistryRc,
    core: CoreRc,
}

/// The loop thread's connection, and what it does between two runs of the loop.
struct Session<'a> {
    main_loop: &'a MainLoopRc,
    turns: &'a Rc<Turns>,
    state: &'a Shared,
    listing: &'a Arc<Listing>,
    reconnect: Option<Reconnect>,
    link: Option<Link>,
    started: &'a mpsc::Sender<Started>,
    /// The devices were listed once: the start is over.
    listed: bool,
    /// The server wasn't there at the start: its first listing is said.
    waited: bool,
    /// Why the last dial failed, said once while it stays the same.
    failed: Option<String>,
}

impl Session<'_> {
    /// Connects over `fd`: the devices go to the listing as they come, and the turns hear once they are all listed
    /// (two round trips: the registry's nodes, then the defaults of the metadata bound in the first) and once the
    /// server is gone.
    fn connect(&mut self, fd: OwnedFd, client_conf: Option<&Path>) -> Result<(), String> {
        let mut context_props = PropertiesBox::new();
        if let Some(conf) = client_conf {
            let conf = conf.to_str().ok_or("the client config's path isn't UTF-8")?;
            context_props.insert(*pipewire::keys::CONFIG_NAME, conf);
        }
        let context = ContextRc::new(self.main_loop, Some(context_props)).map_err(text)?;
        let core = context.connect_fd_rc(fd, None).map_err(text)?;
        let registry = core.get_registry_rc().map_err(text)?;
        self.link = Some(Link {
            _watching: listing::watch(&registry, Arc::clone(self.listing)),
            _core_listener: listen_core(&core, Rc::clone(self.turns))?,
            _registry: registry,
            core,
        });
        Ok(())
    }

    /// Runs the loop until [`Command::Quit`], or the end of a connection that isn't made again.
    fn run(&mut self) -> Result<(), String> {
        loop {
            self.main_loop.run();
            match self.turns.next.take() {
                Some(Turn::Dial) => self.dial(),
                Some(Turn::Ready) => self.ready(),
                Some(Turn::Lost) if self.reconnect.is_some() => self.lost(),
                Some(Turn::Lost) if !self.listed => {
                    return Err(UNLISTED.to_owned());
                }
                Some(Turn::Lost | Turn::Quit) | None => return Ok(()),
            }
        }
    }

    fn ready(&mut self) {
        let Some(link) = &self.link else { return };
        self.state.borrow_mut().resume(&link.core);
        self.failed = None;
        if self.listed {
            log::info!("the PipeWire server is back");
            return;
        }
        self.listed = true;
        self.listing.mark_listed();
        if self.waited {
            log::info!("the PipeWire server is there now: calls can start");
        }
        let _ = self.started.send(Started::Listed);
    }

    /// The server isn't there yet: the start says so, and the loop dials it again.
    fn not_yet(&mut self) {
        self.waited = true;
        let _ = self.started.send(Started::Away);
    }

    fn lost(&mut self) {
        if !self.listed {
            self.not_yet();
            self.failed(UNLISTED.to_owned());
        }
        let mut state = self.state.borrow_mut();
        if state.away.is_none() && self.listed {
            log::warn!("the PipeWire server went away");
        }
        state.lose(Instant::now());
        drop(state);
        self.link = None;
        self.listing.publish(&DeviceList::default());
    }

    fn dial(&mut self) {
        if self.link.is_some() {
            return;
        }
        let Some(reconnect) = &self.reconnect else { return };
        let dialled = reconnect().and_then(|(fd, conf)| self.connect(fd, conf.as_deref()));
        let now = Instant::now();
        let mut state = self.state.borrow_mut();
        match dialled {
            Ok(()) => state.server = Server::Dialled { since: now },
            Err(why) => {
                state.refuse(&why);
                state.put_off(now);
                drop(state);
                self.failed(why);
            }
        }
    }

    /// The server can't be reached (`why`): said once while the reason stays the same, as the loop dials every few
    /// seconds.
    fn failed(&mut self, why: String) {
        if self.failed.as_ref() != Some(&why) {
            log::warn!("no connection to the PipeWire server yet: {why}");
            self.failed = Some(why);
        }
    }
}

fn serve(start: Start, started: &mpsc::Sender<Started>) -> Result<(), String> {
    if start.reconnect.is_some() {
        go_realtime();
    }
    // libwebrtc's stubs of libpipewire's functions stand in for its own in this binary: loaded first
    if !crate::rtc::load_pipewire() {
        log::warn!("libwebrtc couldn't load libpipewire into its stubs");
    }
    pipewire::init();
    let main_loop = MainLoopRc::new(None).map_err(text)?;
    let turns = Rc::new(Turns {
        next: Cell::new(None),
        main_loop: main_loop.downgrade(),
    });
    let ended_wait = if start.reconnect.is_some() {
        ENDED_WAIT
    } else {
        Duration::ZERO
    };
    let state: Shared = Rc::new(RefCell::new(State::new(start.choices, ended_wait)));
    let handler = {
        let (state, turns) = (Rc::clone(&state), Rc::clone(&turns));
        move |command| handle(command, &state, &turns)
    };
    let _receiver = start.commands.attach(main_loop.loop_(), handler);
    let (ticking, asking) = (Rc::clone(&state), Rc::clone(&turns));
    let timer = main_loop.loop_().add_timer(move |_| {
        let turn = ticking.borrow_mut().tick(Instant::now());
        if let Some(turn) = turn {
            asking.ask(turn);
        }
    });
    timer
        .update_timer(Some(SWAP_EVERY), Some(SWAP_EVERY))
        .into_sync_result()
        .map_err(text)?;
    let mut session = Session {
        main_loop: &main_loop,
        turns: &turns,
        state: &state,
        listing: &start.listing,
        reconnect: start.reconnect,
        link: None,
        started,
        listed: false,
        waited: false,
        failed: None,
    };
    match start.fd {
        Some(fd) => session.connect(fd, start.client_conf.as_deref())?,
        None if session.reconnect.is_some() => {
            state.borrow_mut().put_off(Instant::now());
            session.not_yet();
        }
        None => return Err("no connection to start on".to_owned()),
    }
    let ran = session.run();
    state.borrow_mut().entries.clear();
    ran
}

/// Tells `turns` of the second round trip, and of the server's fatal error.
fn listen_core(core: &CoreRc, turns: Rc<Turns>) -> Result<pipewire::core::Listener, String> {
    let first = core.sync(0).map_err(text)?;
    let second = Cell::new(None);
    let syncing = core.downgrade();
    let losing = Rc::clone(&turns);
    Ok(core
        .add_listener_local()
        .done(move |id, seq| {
            if id != PW_ID_CORE {
                return;
            }
            if seq == first {
                second.set(syncing.upgrade().and_then(|core| core.sync(0).ok()));
            } else if Some(seq) == second.get() {
                turns.ask(Turn::Ready);
            }
        })
        .error(move |id, _seq, _res, _message| {
            if id == PW_ID_CORE {
                losing.ask(Turn::Lost);
            }
        })
        .register())
}

fn handle(command: Command, state: &Shared, turns: &Turns) {
    let request = match command {
        Command::Microphone { id, frames, ready } => {
            let queue = frames.clone();
            Request {
                id,
                kind: Some(DeviceKind::Microphone),
                make: Box::new(move |core, target, gate| streams::microphone(core, frames.clone(), target, gate)),
                close: Box::new(move || queue.close()),
                ready,
            }
        }
        Command::Speaker { id, queue, ready } => {
            let closing = queue.clone();
            Request {
                id,
                kind: Some(DeviceKind::Speaker),
                make: Box::new(move |core, target, gate| streams::speaker(core, queue.clone(), target, gate)),
                close: Box::new(move || closing.close()),
                ready,
            }
        }
        Command::Camera { id, frames, ready } => {
            let queue = frames.clone();
            Request {
                id,
                kind: Some(DeviceKind::Camera),
                make: Box::new(move |core, target, gate| streams::camera(core, frames.clone(), target, gate)),
                close: Box::new(move || queue.close()),
                ready,
            }
        }
        Command::Screen {
            id,
            node,
            frames,
            ready,
        } => {
            let queue = frames.clone();
            Request {
                id,
                kind: None,
                make: Box::new(move |core, _, gate| streams::screen(core, frames.clone(), node, gate)),
                close: Box::new(move || queue.close()),
                ready,
            }
        }
        Command::Choose { kind, name } => return choose(&mut state.borrow_mut(), kind, name.as_deref()),
        Command::Close(id) => {
            let mut state = state.borrow_mut();
            state.waiting.retain(|(request, _)| request.id != id);
            state.entries.remove(&id);
            return;
        }
        Command::Quit => return turns.ask(Turn::Quit),
    };
    let mut state = state.borrow_mut();
    if let Server::Up(core) = &state.server {
        let core = core.clone();
        state.admit(&core, request);
        return;
    }
    state.waiting.push((request, Instant::now()));
    if matches!(state.server, Server::Away { .. }) {
        turns.ask(Turn::Dial);
    }
}

/// Takes the user's choice of `kind` and moves the open streams of that kind when it changed.
fn choose(state: &mut State, kind: DeviceKind, name: Option<&str>) {
    if !state.choices.set(kind, name) {
        return;
    }
    // with the server away, the streams made once it is back take the choice
    let State { server, entries, .. } = state;
    if let Server::Up(core) = server {
        for entry in entries.values_mut().filter(|entry| entry.kind == Some(kind)) {
            entry.replace(core, name);
        }
    }
}
