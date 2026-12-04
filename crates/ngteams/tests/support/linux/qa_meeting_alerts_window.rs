//! QA of task 1212 (round 1), in the UI sandbox: a meeting's Reminder and Meeting started switches on its calendar
//! card, as a user meets them. The real app runs mock account a as a child in the sandbox ([`child`]), each run with
//! a fresh mock and store. The parent opens a card through the child, finds the switches and the scope's buttons in
//! the screenshot and clicks them with the sandbox's pointer. It reads the writes that the mock got, the card's
//! notice from the child, and the banners on the sandbox's notification bus.
//!
//! - **The card** (`card`, the mock's made-up week): an online meeting's card shows both switches (Light and Dark).
//!   Reminder on and off: one Outlook `PATCH` each. Meeting started off and on: one `PUT` of the chat's `alerts`
//!   each, and the chat's own properties say so. A refused write shows its notice on the card (Light and Dark), not in
//!   the calendar's bar, goes out once, and its notice goes with its card. An occurrence asks "Change the reminder
//!   for": Cancel sends nothing, "This event" patches the occurrence, "All events in the series" its master. A
//!   cancelled and an all-day event show no switch.
//! - **The read-only mode** (`read-only`): the card shows no switch, and no alert write goes out.
//! - **The banner** (`banner`, a meeting that runs now and an event that is not online): the event that is not online
//!   shows no switch. Meeting started off: no banner for the pushed start nor for the chat's start. A muted group
//!   chat: no banner for its Meet now; unmuted, one. Meeting started on again: the pushed start shows the banner.
//!
//! `QA_MA_RUNS` (comma-separated run names; unset: all). `QA_MA_EVIDENCE`: a directory that gets the shots and the
//! notes too. Shots go to `target/ui-shots/qa1212-*.png`. Every name, id and time is made up. Without weston 15,
//! niri or `dbus-daemon` it says so and passes, unless `GPUI_SMOKE_REQUIRE=1`.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsFd as _, AsRawFd as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use base64::Engine as _;
use image::RgbImage;
use serde_json::{Value, json};
use teams_media::tone::Tone;
use teams_mock::{ABC_CHAT, ChatServiceMock, LAB_A, LAB_B, LAB_C, TENANT, TrouterMock};
use ui_sandbox::bus::Notification;
use ui_sandbox::input::{VirtualInput, keys};
use ui_sandbox::{NIRI_FULL_WINDOW, Running, Sandbox, SandboxOptions, SandboxResult, sandbox_or_skip, wait_until};

#[path = "../window.rs"]
mod support;

#[path = "qa_meeting_alerts_child.rs"]
mod child;

const RUNS_ENV: &str = "QA_MA_RUNS";
const EVIDENCE_ENV: &str = "QA_MA_EVIDENCE";
const STARTUP: Duration = Duration::from_secs(180);
const WAIT: Duration = Duration::from_secs(60);
/// How long a banner may take to come, and how long none coming counts as none.
const BANNER_WAIT: Duration = Duration::from_secs(8);
/// How long a write that went out once is watched for a second send.
const RESEND_WAIT: Duration = Duration::from_secs(10);
/// How long a card takes to read its event whole and its chat's mute.
const CARD_READ: Duration = Duration::from_secs(3);
const SETTLE: Duration = Duration::from_millis(900);
const SCREEN: (u32, u32) = (1280, 800);
/// How many times the banner run's calendar answer is mounted: every read of the run.
const CALENDAR_READS: usize = 400;
/// The made-up conversation a call runs at.
const LINK: &str = "https://api.flightproxy.teams.microsoft.com/api/v2/ep/conv-zz-01-prod-aks.conv.skype.com/conv/QaMadeUp?i=10-0-0-2&amp;e=1";

/// The mock's made-up week (`teams_mock::calendar`): a single Teams meeting, a series' occurrence, a cancelled event
/// and an all-day event, and the chats of the two meetings (each event's chat is named by its place in the week).
const SINGLE: &str = "Product all hands";
const SINGLE_CHAT: &str = "19:meeting_MadeUpMeeting02@thread.v2";
const SERIES: &str = "App migration review";
const SERIES_CHATS: [&str; 2] = [
    "19:meeting_MadeUpMeeting03@thread.v2",
    "19:meeting_MadeUpMeeting09@thread.v2",
];
const SERIES_MASTER: &str = "AAMkMadeUpSeriesmigration";
const CANCELLED: &str = "Canceled: Team standup";
const ALL_DAY: &str = "Release day";

/// The banner run's calendar: a Teams meeting that runs now, and an event that is not online.
const NOW_SUBJECT: &str = "Made-up alerts review";
const NOW_ID: &str = "AAMkMadeUpQaAlertsNow";
const NOW_CHAT: &str = "19:meeting_MadeUpQaAlerts@thread.v2";
const OFFLINE_SUBJECT: &str = "Made-up desk time";
const OFFLINE_ID: &str = "AAMkMadeUpQaDesk";

pub(super) fn main() -> ExitCode {
    let outcome = if std::env::var(child::CHILD_ENV).is_ok() {
        child::child()
    } else {
        parent()
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa_meeting_alerts_window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn say(line: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

fn ensure(holds: bool, what: impl FnOnce() -> String) -> SandboxResult {
    if holds { Ok(()) } else { Err(what().into()) }
}

/// Adds `line` to the evidence notes and says it.
fn note(line: &str) {
    say(&format!("qa: {line}"));
    if let Some(dir) = std::env::var_os(EVIDENCE_ENV).map(PathBuf::from) {
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("notes.txt"))
        {
            let _ = writeln!(file, "{line}");
        }
    }
}

// --- the parent ---

type Run = fn(&mut Qa<'_>) -> SandboxResult;
type Check = (&'static str, Run);

/// A run: its name, its calendar (`None`: the mock's made-up week), the child's mode and its checks.
struct RunSpec {
    name: &'static str,
    calendar: Option<fn() -> Vec<Value>>,
    mode: &'static str,
    checks: &'static [Check],
}

const RUNS: [RunSpec; 3] = [
    RunSpec {
        name: "card",
        calendar: None,
        mode: "normal",
        checks: &CARD_CHECKS,
    },
    RunSpec {
        name: "read-only",
        calendar: None,
        mode: "read-only",
        checks: &READ_ONLY_CHECKS,
    },
    RunSpec {
        name: "banner",
        calendar: Some(banner_calendar),
        mode: "normal",
        checks: &BANNER_CHECKS,
    },
];

fn parent() -> SandboxResult {
    let options = SandboxOptions {
        niri_extra: NIRI_FULL_WINDOW,
        width: SCREEN.0,
        height: SCREEN.1,
        ..SandboxOptions::default()
    };
    let Some(sandbox) = sandbox_or_skip("qa_meeting_alerts_window", &options)? else {
        return Ok(());
    };
    let wanted = std::env::var(RUNS_ENV).unwrap_or_default();
    let (mut passed, mut failed) = (Vec::new(), Vec::new());
    for spec in &RUNS {
        if !wanted.is_empty() && !wanted.split(',').any(|run| run == spec.name) {
            continue;
        }
        say(&format!("qa: run {}", spec.name));
        match run(&sandbox, spec) {
            Ok((mut ok, mut bad)) => {
                passed.append(&mut ok);
                failed.append(&mut bad);
            }
            Err(error) => failed.push((spec.name, format!("the run failed: {error}"))),
        }
    }
    note(&format!("{} passed, {} failed", passed.len(), failed.len()));
    for (name, why) in &failed {
        note(&format!("FAILED {name}: {why}"));
    }
    if failed.is_empty() {
        say("qa_meeting_alerts_window: ok");
        Ok(())
    } else {
        Err(format!("{} checks failed", failed.len()).into())
    }
}

/// The checks that passed, and those that failed with why.
type Tally = (Vec<&'static str>, Vec<(&'static str, String)>);

fn run(sandbox: &Sandbox, spec: &RunSpec) -> SandboxResult<Tally> {
    let world = World::start(spec.calendar.map(|calendar| calendar()))?;
    let dir = tempfile::tempdir_in(world.dir.path())?;
    let app = Child::start(sandbox, &world, dir.path(), spec.mode)?;
    let mut qa = Qa::new(sandbox, &world, app)?;
    for (check, flow) in spec.checks {
        qa.check(check, *flow);
    }
    let Qa {
        app, passed, failed, ..
    } = qa;
    app.quit(sandbox)?;
    Ok((passed, failed))
}

/// One write the mock got: the last path segment before its end (`events/<id>`: the id; `<chat>/properties`: the
/// chat) and its body.
#[derive(Clone, Debug, PartialEq)]
struct Write {
    target: String,
    body: Value,
}

/// One run's mock: its chat service, Trouter, TURN server and calendar.
struct World {
    runtime: tokio::runtime::Runtime,
    mock: Arc<ChatServiceMock>,
    trouter: TrouterMock,
    relay: std::net::SocketAddr,
    dir: tempfile::TempDir,
}

impl World {
    /// The mock; its calendar answers `calendar` at each read, or the made-up week when `None`.
    fn start(calendar: Option<Vec<Value>>) -> SandboxResult<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let mock = Arc::new(runtime.block_on(ChatServiceMock::start())?);
        let trouter = mock.start_trouter()?;
        let dir = tempfile::tempdir()?;
        let relay = mock.start_media(
            dir.path(),
            Tone {
                hz: 880.0,
                amplitude: 0.5,
            },
        )?;
        let chats = [
            (SINGLE_CHAT, SINGLE),
            (SERIES_CHATS[0], SERIES),
            (SERIES_CHATS[1], SERIES),
        ];
        for (chat, topic) in chats.into_iter().chain([(NOW_CHAT, NOW_SUBJECT)]) {
            ensure(mock.add_meeting_chat(chat, topic, &[LAB_B, LAB_A, LAB_C]), || {
                format!("no meeting chat {chat}")
            })?;
        }
        // Teams leaves "Meet now start notifications" off; the Meet now checks need it on
        let mut personal = teams_proto::PersonalSettings::default();
        personal.apply(teams_proto::NotificationChange::MeetNowStart(true))?;
        mock.set_user_property(LAB_A, "userPersonalSettings", personal.json_text());
        if let Some(events) = calendar {
            let answer = json!({"type": "Microsoft.SkypeSpaces.MiddleTier.Models.CalendarEvent", "value": events});
            for _ in 0..CALENDAR_READS {
                runtime.block_on(mock.answer_next("GET", "calendarView", 200, &answer));
            }
        }
        Ok(Self {
            runtime,
            mock,
            trouter,
            relay,
            dir,
        })
    }

    fn child_env(&self, dir: &Path, mode: &str) -> SandboxResult<Vec<(&'static str, String)>> {
        Ok(vec![
            (child::CHILD_ENV, mode.to_owned()),
            (child::ORIGIN_ENV, self.mock.origin()),
            (child::TROUTER_ENV, self.trouter.origin().to_owned()),
            (child::RELAY_ENV, self.relay.to_string()),
            (child::IC3_ENV, self.mock.token(LAB_A).ok_or("the mock's token")?),
            (
                child::SKYPE_ENV,
                self.mock.skypetoken(LAB_A).ok_or("the mock's skypetoken")?,
            ),
            (child::DIR_ENV, dir.to_string_lossy().into_owned()),
        ])
    }

    /// The writes the mock got whose method is `method` and whose path `takes`.
    fn writes(&self, method: &str, takes: impl Fn(&str, Option<&str>) -> bool) -> Vec<Write> {
        let requests = self.runtime.block_on(self.mock.received_requests());
        requests
            .iter()
            .filter(|request| request.method.as_str() == method)
            .filter(|request| {
                let name = request
                    .url
                    .query_pairs()
                    .find(|(key, _)| key == "name")
                    .map(|(_, value)| value.into_owned());
                takes(request.url.path(), name.as_deref())
            })
            .map(|request| {
                let segments: Vec<String> = request
                    .url
                    .path_segments()
                    .map(|segments| {
                        segments
                            .map(|segment| segment.replace("%3A", ":").replace("%3a", ":").replace("%40", "@"))
                            .collect()
                    })
                    .unwrap_or_default();
                let target = match segments.last().map(String::as_str) {
                    Some("properties") => segments.iter().rev().nth(1).cloned().unwrap_or_default(),
                    _ => segments.last().cloned().unwrap_or_default(),
                };
                Write {
                    target,
                    body: serde_json::from_slice(&request.body).unwrap_or(Value::Null),
                }
            })
            .collect()
    }

    /// The reminders the app set: Outlook's `PATCH api/v2.0/me/events/<id>`.
    fn reminder_writes(&self) -> Vec<Write> {
        self.writes("PATCH", |path, _| path.starts_with("/api/v2.0/me/events/"))
    }

    /// The chats' notifications the app set: `PUT …/conversations/<chat>/properties?name=alerts`.
    fn alerts_writes(&self) -> Vec<Write> {
        self.writes("PUT", |path, name| {
            path.ends_with("/properties") && name == Some("alerts")
        })
    }

    /// The requests the app sent that are not a `GET`, as `<method> <path>`.
    fn not_gets(&self) -> Vec<String> {
        let requests = self.runtime.block_on(self.mock.received_requests());
        requests
            .iter()
            .filter(|request| request.method.as_str() != "GET")
            .map(|request| format!("{} {}", request.method, request.url.path()))
            .collect()
    }

    fn refuse_next(&self, method: &str, path_end: &str, status: u16) {
        self.runtime.block_on(self.mock.refuse_next(method, path_end, status));
    }

    /// a's other client (Teams on another device) mutes or unmutes `chat`.
    fn set_alerts_elsewhere(&self, chat: &str, on: bool) -> SandboxResult {
        let url = format!(
            "{}/api/chatsvc/amer/v1/users/ME/conversations/{chat}/properties?name=alerts",
            self.mock.origin()
        );
        let token = self.mock.token(LAB_A).ok_or("no token")?;
        let status = self.runtime.block_on(async {
            reqwest::Client::new()
                .put(url)
                .bearer_auth(token)
                .header("X-MS-Migration", "True")
                .header("BehaviorOverride", "redirectAs404")
                .header("content-type", "application/json")
                .body(json!({"alerts": if on { "true" } else { "false" }}).to_string())
                .send()
                .await
                .map(|answer| answer.status().as_u16())
        })?;
        ensure((200..300).contains(&status), || {
            format!("the other client's mute answered {status}")
        })
    }

    /// a's own `alerts` property of `chat`, as the service gives it back.
    fn own_alerts(&self, chat: &str) -> SandboxResult<Value> {
        let url = format!(
            "{}/api/chatsvc/amer/v1/users/ME/conversations/{chat}",
            self.mock.origin()
        );
        let token = self.mock.token(LAB_A).ok_or("no token")?;
        let body = self.runtime.block_on(async {
            let answer = reqwest::Client::new()
                .get(url)
                .bearer_auth(token)
                .header("X-MS-Migration", "True")
                .header("BehaviorOverride", "redirectAs404")
                .send()
                .await?;
            answer.text().await
        })?;
        let read: Value = serde_json::from_str(&body)?;
        Ok(read["properties"]["alerts"].clone())
    }

    /// b pushes a meeting's start to a's calling endpoint, as the calling service does (`evt` 128, its `gp` base64
    /// JSON).
    fn push(&self, kind: &str, thread: &str, call: &str, subject: Option<&str>) {
        let mut payload = json!({
            "_synthetic": true,
            "notificationType": kind,
            "callId": call,
            "threadId": thread,
            "messageId": "0",
            "groupCallInitiator": LAB_B,
            "groupCallInitiatorDisplayName": "Lab B",
            "meetingInfo": {"tenantId": TENANT, "organizerId": LAB_B.rsplit(':').next().unwrap_or_default()},
        });
        if let Some(subject) = subject {
            payload["subject"] = json!(subject);
        }
        let gp = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
        let _ = self.trouter.deliver_call(LAB_A, "", &json!({"evt": 128, "gp": gp}));
    }

    /// b's call start (or end) as the chat's `Event/Call` message.
    fn chat_call(&self, chat: &str, call: &str, started: bool, huddle: bool) -> SandboxResult {
        let kind = if huddle {
            "<conversationType>\"huddleGroupCall\"</conversationType>"
        } else {
            ""
        };
        let content = if started {
            format!(
                "<partlist type=\"started\" alt=\"\"><part identity=\"{LAB_B}\"><name>{LAB_B}</name></part></partlist>\
                 {kind}<callEventType>callStarted</callEventType>\
                 <conversationUrl>{LINK}</conversationUrl><callId>{call}</callId>"
            )
        } else {
            format!(
                "<ended/><partlist alt=\"\" count=\"0\"></partlist>{kind}\
                 <callEventType>callEnded</callEventType><conversationUrl>{LINK}</conversationUrl><callId>{call}</callId>"
            )
        };
        self.mock
            .add_message(chat, (LAB_B, "Lab B"), "Event/Call", &content)
            .map(|_| ())
            .ok_or_else(|| format!("no chat {chat}").into())
    }
}

/// The child app in the sandbox: its process, its trace and its next question's id.
struct Child {
    running: Running,
    trace: TraceReader,
    next: u64,
}

impl Child {
    /// a's app on its store and settings in `dir`, in `mode` (`normal` or `read-only`).
    fn start(sandbox: &Sandbox, world: &World, dir: &Path, mode: &str) -> SandboxResult<Self> {
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd().to_string();
        let env = world.child_env(dir, mode)?;
        let mut all: Vec<(&str, &str)> = env.iter().map(|(key, value)| (*key, value.as_str())).collect();
        all.push((child::TRACE_FD_ENV, &fd));
        let _ = fs::remove_file(sandbox.path(child::ASK));
        let spawned = sandbox.spawn_with_fds(&std::env::current_exe()?, &[], &all, &[writer.as_fd()])?;
        drop(writer);
        let mut app = Self {
            running: Running::new(spawned)?,
            trace: TraceReader::start(reader),
            next: 0,
        };
        app.running
            .line_where(STARTUP, |line| line == "ready")
            .map_err(|error| app.running.fail(&format!("no ready line: {error:?}{}", sandbox.logs())))?;
        app.trace
            .since("status connected", |line| is(line, "status", "connected"))?;
        if mode == "normal" {
            app.trace
                .since("calling registered", |line| is(line, "calling", "registered"))?;
        }
        thread::sleep(Duration::from_secs(2));
        Ok(app)
    }

    /// Asks the child `question` (`<verb> <rest>`); its answer.
    fn ask(&mut self, sandbox: &Sandbox, question: &str) -> SandboxResult<Value> {
        self.next += 1;
        let id = self.next;
        let staged = sandbox.path(&format!("{}.staged", child::ASK));
        fs::write(&staged, format!("{id} {question}"))?;
        fs::rename(&staged, sandbox.path(child::ASK))?;
        let prefix = format!("answer {id} ");
        let line = self
            .running
            .line_where(WAIT, |line| line.starts_with(&prefix))
            .map_err(|error| self.running.fail(&format!("no answer to {question}: {error:?}")))?;
        Ok(serde_json::from_str(&line[prefix.len()..])?)
    }

    fn quit(mut self, sandbox: &Sandbox) -> SandboxResult {
        fs::write(sandbox.path(child::ASK), "0 quit")?;
        self.running
            .line_where(WAIT, |line| line == "quit")
            .map_err(|error| self.running.fail(&format!("did not quit: {error:?}")))?;
        let (status, stderr) = self.running.finish(WAIT)?;
        ensure(status.success(), || format!("exited {status}: {stderr}"))
    }
}

/// The child's view trace, line by line as it comes.
struct TraceReader {
    lines: mpsc::Receiver<Value>,
    seen: Vec<Value>,
}

impl TraceReader {
    fn start(reader: io::PipeReader) -> Self {
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line).unwrap_or(Value::String(line));
                let _ = sender.send(value);
            }
        });
        Self {
            lines,
            seen: Vec::new(),
        }
    }

    fn since(&mut self, what: &str, found: impl Fn(&Value) -> bool) -> SandboxResult<Value> {
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line);
        }
        if let Some(line) = self.seen.iter().find(|line| found(line)) {
            return Ok(line.clone());
        }
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .map_err(|_| format!("no trace line {what}"))?;
            let hit = found(&line);
            self.seen.push(line.clone());
            if hit {
                return Ok(line);
            }
        }
    }
}

fn is(line: &Value, view: &str, change: &str) -> bool {
    line["view"] == view && line["change"] == change
}

/// The checks' view of a run: the sandbox, the mock, the app, the pointer and the tally.
struct Qa<'a> {
    sandbox: &'a Sandbox,
    world: &'a World,
    app: Child,
    input: VirtualInput,
    passed: Vec<&'static str>,
    failed: Vec<(&'static str, String)>,
}

impl<'a> Qa<'a> {
    fn new(sandbox: &'a Sandbox, world: &'a World, app: Child) -> SandboxResult<Self> {
        Ok(Self {
            sandbox,
            world,
            app,
            input: sandbox.input()?,
            passed: Vec::new(),
            failed: Vec::new(),
        })
    }

    fn check(&mut self, name: &'static str, flow: Run) {
        match flow(self) {
            Ok(()) => {
                note(&format!("ok {name}"));
                self.passed.push(name);
            }
            Err(error) => {
                note(&format!("FAILED {name}: {error}"));
                let _ = self.shot(&format!("failed-{name}"));
                self.failed.push((name, error.to_string()));
            }
        }
    }

    fn ask(&mut self, question: &str) -> SandboxResult<Value> {
        let answer = self.app.ask(self.sandbox, question)?;
        if let Some(error) = answer["error"].as_str() {
            return Err(format!("{question}: {error}").into());
        }
        Ok(answer)
    }

    /// The pointer rests on the rail, away from the card.
    fn park(&mut self) -> SandboxResult {
        self.input.move_to(30, SCREEN.1 - 60)
    }

    /// Screenshots the screen as `qa1212-<name>.png` under `target/ui-shots/` (and the evidence dir).
    fn shot(&mut self, name: &str) -> SandboxResult<PathBuf> {
        self.park()?;
        thread::sleep(SETTLE);
        let file = format!("qa1212-{name}.png");
        let png = self.sandbox.screenshot(&file, true)?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .map_or_else(|| PathBuf::from("target"), Path::to_owned)
            .join("ui-shots");
        fs::create_dir_all(&dir)?;
        fs::copy(&png, dir.join(&file))?;
        if let Some(evidence) = std::env::var_os(EVIDENCE_ENV) {
            let evidence = PathBuf::from(evidence).join("shots");
            fs::create_dir_all(&evidence)?;
            fs::copy(&png, evidence.join(&file))?;
        }
        say(&format!("qa: shot {file}"));
        Ok(png)
    }

    fn image(&mut self, name: &str) -> SandboxResult<RgbImage> {
        let png = self.shot(name)?;
        Ok(image::open(png)?.to_rgb8())
    }

    fn click(&mut self, (x, y): (u32, u32)) -> SandboxResult {
        self.input.click(x, y, keys::BTN_LEFT)?;
        thread::sleep(SETTLE);
        Ok(())
    }

    fn theme(&mut self, theme: &str) -> SandboxResult {
        self.ask(&format!("theme {theme}"))?;
        thread::sleep(SETTLE);
        Ok(())
    }

    /// Opens the card of the event titled `subject` once the calendar shows it; its id.
    fn open_card(&mut self, subject: &str) -> SandboxResult<String> {
        self.ask("close-card")?;
        let deadline = Instant::now() + WAIT;
        loop {
            let answer = self.app.ask(self.sandbox, &format!("card {subject}"))?;
            if let Some(id) = answer["card"].as_str() {
                thread::sleep(CARD_READ);
                return Ok(id.to_owned());
            }
            if Instant::now() > deadline {
                return Err(format!("no card of {subject}: {answer}").into());
            }
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// The event titled `subject` as the calendar shows it.
    fn event(&mut self, subject: &str) -> SandboxResult<Value> {
        let events = self.ask("events")?;
        events["events"]
            .as_array()
            .and_then(|events| events.iter().find(|event| event["subject"] == subject).cloned())
            .ok_or_else(|| format!("no event {subject}: {events}").into())
    }

    /// The card's switches on the screen now, top first.
    fn switches(&mut self, name: &str) -> SandboxResult<Vec<(u32, u32)>> {
        let image = self.image(name)?;
        let found = pixels::switches(&image);
        say(&format!("qa: switches in {name}: {found:?}"));
        Ok(found)
    }

    /// The card's two switches (Reminder, Meeting started).
    fn two_switches(&mut self, name: &str) -> SandboxResult<((u32, u32), (u32, u32))> {
        match self.switches(name)?.as_slice() {
            [reminder, started] => Ok((*reminder, *started)),
            other => Err(format!("{} switches on the card, not 2: {other:?}", other.len()).into()),
        }
    }

    /// Waits until `writes` holds `count` writes; they.
    fn writes_until(
        &self,
        what: &str,
        count: usize,
        writes: impl Fn(&World) -> Vec<Write>,
    ) -> SandboxResult<Vec<Write>> {
        wait_until(WAIT, || {
            let got = writes(self.world);
            (got.len() >= count).then_some(got)
        })
        .ok_or_else(|| format!("{what}: fewer than {count} writes: {:?}", writes(self.world)).into())
    }

    /// Waits until the card's notice is `notice`, with no notice in the calendar's bar.
    fn notice_until(&mut self, notice: &str) -> SandboxResult {
        let deadline = Instant::now() + WAIT;
        loop {
            let state = self.ask("state")?;
            if state["card_notice"] == notice {
                return ensure(state["notice"].is_null(), || {
                    format!("the notice also shows in the calendar's bar: {state}")
                });
            }
            if Instant::now() > deadline {
                return Err(format!("the notice {notice:?} never showed: {state}").into());
            }
            thread::sleep(Duration::from_millis(300));
        }
    }

    /// The started meetings' banners since `seen`.
    fn banners(&self, seen: usize) -> Vec<Notification> {
        self.sandbox
            .bus()
            .notifications()
            .into_iter()
            .skip(seen)
            .filter(|notice| notice.body.contains(" started "))
            .collect()
    }

    fn seen(&self) -> usize {
        self.sandbox.bus().notifications().len()
    }

    fn banner_after(&self, seen: usize, what: &str) -> SandboxResult<Notification> {
        wait_until(BANNER_WAIT, || self.banners(seen).first().cloned())
            .ok_or_else(|| format!("no banner for {what}").into())
    }

    fn no_banner_after(&self, seen: usize, what: &str) -> SandboxResult {
        thread::sleep(BANNER_WAIT);
        let banners = self.banners(seen);
        ensure(banners.is_empty(), || format!("a banner for {what}: {banners:?}"))
    }
}

// --- the card run ---

const CARD_CHECKS: [Check; 9] = [
    (
        "an_online_meeting_s_card_shows_both_switches_in_light_and_dark",
        both_switches,
    ),
    ("reminder_on_then_off_sends_one_outlook_patch_each", reminder_on_off),
    (
        "meeting_started_off_then_on_puts_the_chat_s_alerts_once_each",
        started_off_on,
    ),
    (
        "a_refused_reminder_shows_the_notice_on_the_card_and_goes_out_once",
        refused_reminder,
    ),
    (
        "a_refused_meeting_started_shows_the_notice_on_its_card_only_and_goes_out_once",
        refused_started,
    ),
    ("an_occurrence_s_scope_cancel_sends_nothing", scope_cancel),
    ("an_occurrence_s_this_event_patches_the_occurrence", scope_this_event),
    ("an_occurrence_s_all_events_patches_the_series_master", scope_series),
    (
        "a_cancelled_or_all_day_event_shows_no_switch",
        no_switch_cancelled_all_day,
    ),
];

fn both_switches(qa: &mut Qa<'_>) -> SandboxResult {
    qa.ask("calendar")?;
    qa.open_card(SINGLE)?;
    note(&format!("the card of {SINGLE}: {}", qa.ask("state")?));
    qa.two_switches("card-light")?;
    qa.theme("dark")?;
    let dark = qa.two_switches("card-dark");
    qa.theme("light")?;
    dark.map(|_| ())
}

fn reminder_on_off(qa: &mut Qa<'_>) -> SandboxResult {
    let id = qa.open_card(SINGLE)?;
    let (reminder, _) = qa.two_switches("reminder-before")?;
    qa.click(reminder)?;
    let first = qa.writes_until("reminder on", 1, World::reminder_writes)?;
    note(&format!("reminder on: {first:?}"));
    let on = json!({"IsReminderOn": true, "ReminderMinutesBeforeStart": 15});
    ensure(
        first
            == [Write {
                target: id.clone(),
                body: on.clone(),
            }],
        || format!("reminder on wrote {first:?}"),
    )?;
    qa.shot("reminder-on")?;
    qa.click(reminder)?;
    let both = qa.writes_until("reminder off", 2, World::reminder_writes)?;
    note(&format!("reminder off: {both:?}"));
    let off = Write {
        target: id,
        body: json!({"IsReminderOn": false}),
    };
    ensure(both.get(1) == Some(&off), || format!("reminder off wrote {both:?}"))?;
    thread::sleep(RESEND_WAIT);
    let after = qa.world.reminder_writes();
    ensure(after.len() == 2, || format!("more reminder writes went out: {after:?}"))?;
    qa.shot("reminder-off").map(|_| ())
}

fn started_off_on(qa: &mut Qa<'_>) -> SandboxResult {
    qa.open_card(SINGLE)?;
    let (_, started) = qa.two_switches("started-before")?;
    qa.click(started)?;
    let first = qa.writes_until("meeting started off", 1, World::alerts_writes)?;
    note(&format!("meeting started off: {first:?}"));
    let muted = Write {
        target: SINGLE_CHAT.to_owned(),
        body: json!({"alerts": "false"}),
    };
    ensure(first == [muted], || format!("meeting started off wrote {first:?}"))?;
    let own = qa.world.own_alerts(SINGLE_CHAT)?;
    ensure(own == "false", || {
        format!("the chat's own alerts after the mute: {own}")
    })?;
    qa.shot("started-off-light")?;
    qa.theme("dark")?;
    qa.shot("started-off-dark")?;
    qa.theme("light")?;
    qa.click(started)?;
    let both = qa.writes_until("meeting started on", 2, World::alerts_writes)?;
    note(&format!("meeting started on: {both:?}"));
    let unmuted = Write {
        target: SINGLE_CHAT.to_owned(),
        body: json!({"alerts": "true"}),
    };
    ensure(both.get(1) == Some(&unmuted), || {
        format!("meeting started on wrote {both:?}")
    })?;
    thread::sleep(RESEND_WAIT);
    let after = qa.world.alerts_writes();
    ensure(after.len() == 2, || format!("more alerts writes went out: {after:?}"))
}

fn refused_reminder(qa: &mut Qa<'_>) -> SandboxResult {
    let id = qa.open_card(SINGLE)?;
    let before = qa.world.reminder_writes().len();
    qa.world.refuse_next("PATCH", &id, 403);
    let (reminder, _) = qa.two_switches("refused-reminder-before")?;
    qa.click(reminder)?;
    qa.writes_until("the refused reminder", before + 1, World::reminder_writes)?;
    qa.notice_until(teams_ui::calendar_view::REMINDER_NOT_CHANGED)?;
    qa.shot("refused-reminder-notice")?;
    qa.theme("dark")?;
    let dark = qa.shot("refused-reminder-notice-dark");
    qa.theme("light")?;
    dark?;
    thread::sleep(RESEND_WAIT);
    let after = qa.world.reminder_writes();
    note(&format!("reminder writes after the refusal: {after:?}"));
    ensure(after.len() == before + 1, || {
        format!("the refused reminder went out again: {after:?}")
    })
}

fn refused_started(qa: &mut Qa<'_>) -> SandboxResult {
    qa.open_card(SINGLE)?;
    let before = qa.world.alerts_writes().len();
    qa.world.refuse_next("PUT", "/properties", 500);
    let (_, started) = qa.two_switches("refused-started-before")?;
    qa.click(started)?;
    qa.writes_until("the refused meeting started", before + 1, World::alerts_writes)?;
    qa.notice_until(teams_ui::calendar_view::START_ALERTS_NOT_CHANGED)?;
    qa.shot("refused-started-notice")?;
    // the notice goes with its card
    qa.open_card(SERIES)?;
    let state = qa.ask("state")?;
    note(&format!("another card after the refusal: {state}"));
    ensure(state["card_notice"].is_null() && state["notice"].is_null(), || {
        format!("the notice stays on another card: {state}")
    })?;
    qa.shot("refused-started-other-card")?;
    thread::sleep(RESEND_WAIT);
    let after = qa.world.alerts_writes();
    note(&format!("alerts writes after the refusal: {after:?}"));
    ensure(after.len() == before + 1, || {
        format!("the refused alerts went out again: {after:?}")
    })
}

/// Opens the series' occurrence and turns its Reminder over: the scope's items (its line, This event, All events in
/// the series, Cancel) on the screen, and the occurrence's id.
fn ask_scope(qa: &mut Qa<'_>, shot: &str) -> SandboxResult<(Vec<(u32, u32)>, String)> {
    let id = qa.open_card(SERIES)?;
    let (reminder, started) = qa.two_switches(&format!("{shot}-before"))?;
    qa.click(reminder)?;
    let image = qa.image(shot)?;
    // the card is centred: it grows by the scope's lines both up and down
    let moved = pixels::switches(&image);
    let [reminder_now, started_now] = moved.as_slice() else {
        return Err(format!("the switches with the scope: {moved:?}").into());
    };
    ensure(started_now.1 - reminder_now.1 > started.1 - reminder.1, || {
        format!("the scope did not show: the switches {moved:?}, before {reminder:?} {started:?}")
    })?;
    let items = pixels::scope_items(&image, reminder_now.1 + 18, started_now.1 - 18);
    say(&format!("qa: the scope's items {items:?}"));
    ensure(items.len() == 4, || {
        format!("{} items in the scope, not 4: {items:?}", items.len())
    })?;
    Ok((items, id))
}

fn scope_cancel(qa: &mut Qa<'_>) -> SandboxResult {
    let before = qa.world.reminder_writes().len();
    let (items, _) = ask_scope(qa, "scope-light")?;
    qa.theme("dark")?;
    qa.shot("scope-dark")?;
    qa.theme("light")?;
    qa.click(items[3])?;
    thread::sleep(RESEND_WAIT);
    let after = qa.world.reminder_writes();
    ensure(after.len() == before, || format!("Cancel sent a reminder: {after:?}"))?;
    let switches = qa.switches("scope-cancelled")?;
    ensure(switches.len() == 2, || format!("after Cancel: {switches:?}"))
}

fn scope_this_event(qa: &mut Qa<'_>) -> SandboxResult {
    let before = qa.world.reminder_writes().len();
    let (items, id) = ask_scope(qa, "scope-this-event")?;
    let event = qa.event(SERIES)?;
    note(&format!("the occurrence: {event}"));
    qa.click(items[1])?;
    let writes = qa.writes_until("This event", before + 1, World::reminder_writes)?;
    note(&format!("This event: {:?}", writes.last()));
    ensure(writes.last().is_some_and(|write| write.target == id), || {
        format!("This event wrote {writes:?}, not to {id}")
    })
}

fn scope_series(qa: &mut Qa<'_>) -> SandboxResult {
    let before = qa.world.reminder_writes().len();
    let (items, _) = ask_scope(qa, "scope-series")?;
    qa.click(items[2])?;
    let writes = qa.writes_until("All events in the series", before + 1, World::reminder_writes)?;
    note(&format!("All events in the series: {:?}", writes.last()));
    ensure(writes.last().is_some_and(|write| write.target == SERIES_MASTER), || {
        format!("All events in the series wrote {writes:?}, not to {SERIES_MASTER}")
    })
}

fn no_switch_cancelled_all_day(qa: &mut Qa<'_>) -> SandboxResult {
    for (subject, shot) in [(CANCELLED, "cancelled"), (ALL_DAY, "all-day")] {
        qa.open_card(subject)?;
        let switches = qa.switches(shot)?;
        ensure(switches.is_empty(), || {
            format!("{subject}'s card shows switches {switches:?}")
        })?;
    }
    qa.ask("close-card").map(|_| ())
}

// --- the read-only run ---

const READ_ONLY_CHECKS: [Check; 1] = [("the_read_only_mode_shows_no_switch_and_writes_no_alert", read_only)];

fn read_only(qa: &mut Qa<'_>) -> SandboxResult {
    qa.ask("calendar")?;
    qa.open_card(SINGLE)?;
    let switches = qa.switches("read-only")?;
    ensure(switches.is_empty(), || {
        format!("the read-only card shows switches {switches:?}")
    })?;
    let sent = qa.world.not_gets();
    note(&format!("the read-only app's requests that are not a GET: {sent:?}"));
    ensure(
        qa.world.reminder_writes().is_empty() && qa.world.alerts_writes().is_empty(),
        || format!("the read-only app wrote an alert: {sent:?}"),
    )
}

// --- the banner run ---

/// The calendar's form of a time: `2026-11-13T10:00:00.0000000Z`.
fn iso(at: chrono::DateTime<chrono::Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S.0000000Z").to_string()
}

/// A made-up event on a's calendar, `start` seconds from now, `minutes` long, b its organizer; a Teams meeting in
/// `chat` when it has one.
fn event(id: &str, subject: &str, start: i64, minutes: i64, chat: Option<&str>) -> Value {
    let starts = chrono::Utc::now() + chrono::Duration::seconds(start);
    let mut event = json!({
        "objectId": id, "subject": subject,
        "startTime": iso(starts), "endTime": iso(starts + chrono::Duration::minutes(minutes)),
        "isAllDayEvent": false, "eventType": "Single", "isCancelled": false, "isOnlineMeeting": chat.is_some(),
        "isOrganizer": false, "myResponseType": "Accepted", "showAs": "Busy",
        "organizerName": "Lab B", "organizerAddress": "lab-b@lab.example.com",
        "location": if chat.is_some() { "Microsoft Teams Meeting" } else { "Room 1" }, "isPrivate": false,
        "isReminderSet": false, "reminderMinutesBeforeStart": 15,
        "attendees": [{"name": "Lab B", "address": "lab-b@lab.example.com"}, {"name": "Lab A", "address": "a@example.com"}],
    });
    if let Some(chat) = chat {
        event["skypeTeamsMeetingUrl"] = json!(format!(
            "https://teams.microsoft.com/l/meetup-join/{}/0?context=%7b%22Tid%22%3a%22{TENANT}%22%2c%22Oid%22%3a%22{}%22%7d",
            chat.replace(':', "%3a").replace('@', "%40"),
            LAB_B.rsplit(':').next().unwrap_or_default(),
        ));
        event["skypeTeamsData"] = json!(json!({"cid": chat, "type": 0}).to_string());
    }
    event
}

fn banner_calendar() -> Vec<Value> {
    vec![
        event(NOW_ID, NOW_SUBJECT, -60, 60, Some(NOW_CHAT)),
        event(OFFLINE_ID, OFFLINE_SUBJECT, 2 * 3600, 30, None),
    ]
}

const BANNER_CHECKS: [Check; 4] = [
    ("an_event_that_is_not_online_shows_no_switch", offline_event),
    (
        "meeting_started_off_shows_no_banner_for_the_push_or_the_chat_s_start",
        started_off_no_banner,
    ),
    ("a_muted_group_chat_shows_no_banner_for_its_meet_now", muted_meet_now),
    ("meeting_started_on_again_shows_the_banner", started_on_banner),
];

fn offline_event(qa: &mut Qa<'_>) -> SandboxResult {
    qa.ask("calendar")?;
    qa.ask("day")?;
    qa.open_card(OFFLINE_SUBJECT)?;
    let switches = qa.switches("not-online")?;
    ensure(switches.is_empty(), || format!("the card shows switches {switches:?}"))?;
    qa.open_card(NOW_SUBJECT)?;
    qa.two_switches("now-meeting").map(|_| ())
}

/// Opens the meeting that runs now and turns its Meeting started over: the chat's `alerts` it wrote is `alerts`.
fn switch_started(qa: &mut Qa<'_>, alerts: &str, shot: &str) -> SandboxResult {
    qa.open_card(NOW_SUBJECT)?;
    let before = qa.world.alerts_writes().len();
    let (_, started) = qa.two_switches(shot)?;
    qa.click(started)?;
    let writes = qa.writes_until("meeting started", before + 1, World::alerts_writes)?;
    let wanted = Write {
        target: NOW_CHAT.to_owned(),
        body: json!({"alerts": alerts}),
    };
    ensure(writes.last() == Some(&wanted), || {
        format!("meeting started wrote {writes:?}")
    })?;
    qa.ask("close-card").map(|_| ())
}

fn started_off_no_banner(qa: &mut Qa<'_>) -> SandboxResult {
    switch_started(qa, "false", "now-started-on")?;
    let seen = qa.seen();
    qa.world.push("MeetingStart", NOW_CHAT, "qa-call-1", Some(NOW_SUBJECT));
    let pushed = qa.no_banner_after(seen, "the pushed start of the muted meeting");
    qa.world.chat_call(NOW_CHAT, "qa-call-2", true, false)?;
    let chat = qa.no_banner_after(seen, "the chat's start of the muted meeting");
    qa.shot("muted-meeting-started")?;
    qa.world.chat_call(NOW_CHAT, "qa-call-2", false, false)?;
    pushed?;
    chat
}

fn muted_meet_now(qa: &mut Qa<'_>) -> SandboxResult {
    qa.world.set_alerts_elsewhere(ABC_CHAT, false)?;
    let seen = qa.seen();
    qa.world.push("HuddleMeetingStart", ABC_CHAT, "qa-call-3", None);
    qa.world.chat_call(ABC_CHAT, "qa-call-3", true, true)?;
    let muted = qa.no_banner_after(seen, "the Meet now of the muted group chat");
    qa.world.chat_call(ABC_CHAT, "qa-call-3", false, true)?;
    muted?;
    qa.world.set_alerts_elsewhere(ABC_CHAT, true)?;
    let seen = qa.seen();
    qa.world.push("HuddleMeetingStart", ABC_CHAT, "qa-call-4", None);
    qa.world.chat_call(ABC_CHAT, "qa-call-4", true, true)?;
    let banner = qa.banner_after(seen, "the Meet now of the group chat unmuted");
    qa.world.chat_call(ABC_CHAT, "qa-call-4", false, true)?;
    let banner = banner?;
    note(&format!("unmuted Meet now: {:?}: {:?}", banner.summary, banner.body));
    qa.sandbox.bus().invoke_action(banner.id, "dismiss").ok();
    Ok(())
}

fn started_on_banner(qa: &mut Qa<'_>) -> SandboxResult {
    switch_started(qa, "true", "now-started-off")?;
    let seen = qa.seen();
    qa.world.push("MeetingStart", NOW_CHAT, "qa-call-5", Some(NOW_SUBJECT));
    let banner = qa.banner_after(seen, "the pushed start after Meeting started on");
    qa.shot("unmuted-meeting-banner")?;
    let banner = banner?;
    note(&format!("unmuted meeting: {:?}: {:?}", banner.summary, banner.body));
    ensure(
        banner.summary == NOW_SUBJECT && banner.body == "Lab B started the meeting",
        || format!("the banner: {:?}: {:?}", banner.summary, banner.body),
    )
}

/// The card's switches and the scope's buttons found in a screenshot. The card is centred over the dimmed calendar;
/// its background is the most common colour in its middle. A switch is a pill 26 to 46 px wide at the card's right
/// edge, its rows 14 to 26 px tall (an on switch's thumb breaks its middle rows). Text, a 1–2 px line, a wide box or a tall
/// button is never taken for one.
mod pixels {
    use std::collections::HashMap;

    use image::RgbImage;

    type Rgb = [u8; 3];

    fn at(image: &RgbImage, x: u32, y: u32) -> Rgb {
        image.get_pixel(x, y).0
    }

    fn distance(a: Rgb, b: Rgb) -> u32 {
        a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(b))).sum()
    }

    /// Text and buttons: far from the background.
    fn ink(image: &RgbImage, x: u32, y: u32, background: Rgb) -> bool {
        distance(at(image, x, y), background) > 48
    }

    /// A switch's track: an off one is a pale tint of the background (Teams Light: 232,235,250 on white).
    fn tint(image: &RgbImage, x: u32, y: u32, background: Rgb) -> bool {
        distance(at(image, x, y), background) > 20
    }

    /// The card's background: the most common colour in the middle of the screen.
    fn background(image: &RgbImage) -> Rgb {
        let (width, height) = image.dimensions();
        let mut counts: HashMap<Rgb, u32> = HashMap::new();
        for y in (height * 2 / 5..height * 3 / 5).step_by(2) {
            for x in (width * 2 / 5..width * 3 / 5).step_by(2) {
                *counts.entry(at(image, x, y)).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map_or([255, 255, 255], |(colour, _)| colour)
    }

    /// The card's box `(left, right, top, bottom)`: from the middle of the screen outward, the last columns and rows
    /// of which a third or more is the card's background (the calendar's left pane is white too, but a border parts
    /// it from the card).
    fn card(image: &RgbImage, background: Rgb) -> (u32, u32, u32, u32) {
        let (width, height) = image.dimensions();
        let same = |x: u32, y: u32| distance(at(image, x, y), background) <= 6;
        let column = |x: u32| (height / 3..height * 2 / 3).filter(|y| same(x, *y)).count() * 3 >= (height / 3) as usize;
        let right = (width / 2..width).find(|x| !column(*x)).unwrap_or(width) - 1;
        let left = (0..=width / 2).rev().find(|x| !column(*x)).map_or(0, |x| x + 1);
        let row = |y: u32| (left..=right).filter(|x| same(*x, y)).count() * 3 >= (right - left + 1) as usize;
        let bottom = (height / 2..height).find(|y| !row(*y)).unwrap_or(height) - 1;
        let top = (0..=height / 2).rev().find(|y| !row(*y)).map_or(0, |y| y + 1);
        (left, right, top, bottom)
    }

    /// The runs of tint in row `y` between `left` and `right`, as `(start, end)`.
    fn runs(image: &RgbImage, y: u32, (left, right): (u32, u32), background: Rgb) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let mut start = None;
        for x in left..=right {
            match (tint(image, x, y, background), start) {
                (true, None) => start = Some(x),
                (false, Some(begun)) => {
                    out.push((begun, x - 1));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(begun) = start {
            out.push((begun, right));
        }
        out
    }

    /// Rows (with an x range each) grouped into bands when at most `gap` rows apart.
    fn bands(rows: Vec<(u32, (u32, u32))>, gap: u32) -> Vec<Vec<(u32, (u32, u32))>> {
        let mut bands: Vec<Vec<(u32, (u32, u32))>> = Vec::new();
        for row in rows {
            match bands.last_mut() {
                Some(band) if band.last().is_some_and(|last| row.0 - last.0 <= gap) => band.push(row),
                _ => bands.push(vec![row]),
            }
        }
        bands
    }

    /// The middles of the card's switches, top first.
    pub fn switches(image: &RgbImage) -> Vec<(u32, u32)> {
        let background = background(image);
        let (left, right, top, bottom) = card(image, background);
        let rows: Vec<(u32, (u32, u32))> = (top..=bottom)
            .filter_map(|y| {
                runs(image, y, (left, right), background)
                    .into_iter()
                    .find(|(start, end)| (26..=46).contains(&(end - start + 1)) && *end + 30 >= right)
                    .map(|run| (y, run))
            })
            .collect();
        bands(rows, 18)
            .into_iter()
            .filter(|band| {
                let span = band.last().map_or(0, |last| last.0) - band.first().map_or(0, |first| first.0) + 1;
                band.len() >= 2 && (14..=26).contains(&span)
            })
            .filter_map(|band| {
                let (first, last) = (band.first()?.0, band.last()?.0);
                let (start, end) = band
                    .iter()
                    .map(|(_, run)| *run)
                    .max_by_key(|(start, end)| end - start)?;
                Some((u32::midpoint(start, end), u32::midpoint(first, last)))
            })
            .collect()
    }

    /// The middles of the items between rows `top` and `bottom` of the card, in reading order: groups of ink at least
    /// 6 px apart, line by line.
    pub fn scope_items(image: &RgbImage, top: u32, bottom: u32) -> Vec<(u32, u32)> {
        let background = background(image);
        let (left, right, _, _) = card(image, background);
        let (left, right) = (left + 4, right.saturating_sub(4));
        let rows: Vec<(u32, (u32, u32))> = (top..bottom)
            .filter(|y| (left..=right).any(|x| ink(image, x, *y, background)))
            .map(|y| (y, (left, right)))
            .collect();
        bands(rows, 2)
            .into_iter()
            .filter(|band| band.len() >= 8)
            .flat_map(|band| line_items(image, &band, (left, right), background))
            .collect()
    }

    fn line_items(
        image: &RgbImage,
        band: &[(u32, (u32, u32))],
        (left, right): (u32, u32),
        background: Rgb,
    ) -> Vec<(u32, u32)> {
        let (first, last) = (band.first().map_or(0, |row| row.0), band.last().map_or(0, |row| row.0));
        let inked: Vec<u32> = (left..=right)
            .filter(|x| (first..=last).any(|y| ink(image, *x, y, background)))
            .collect();
        let mut groups: Vec<(u32, u32)> = Vec::new();
        for x in inked {
            match groups.last_mut() {
                Some(group) if x - group.1 < 6 => group.1 = x,
                _ => groups.push((x, x)),
            }
        }
        groups
            .into_iter()
            .map(|(start, end)| (u32::midpoint(start, end), u32::midpoint(first, last)))
            .collect()
    }
}
