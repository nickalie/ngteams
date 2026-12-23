# Developing ngteams

The technical guide to the project; the [README](../README.md) is the introduction for people using the app.

A native Microsoft Teams client for Linux in Rust + GPUI, for work/school accounts. It uses Teams' internal APIs,
with the web client as the protocol reference. `ngteams` is the only client binary: installed for the user's own
accounts, or run with isolated lab accounts through `scripts/run-lab.sh`. `proto-lab` remains the browser capture,
scenario and bundle-analysis tool.

The app has chats, rich-text compose, reactions, search, teams and channels, notifications and tray support,
audio/video calls, and the calendar and meeting flows. Earlier milestone outcomes and measurements remain in
[the acceptance records](m3-acceptance.md) and [completed plans](plans/completed/); they describe the code
and live runs at those milestones, rather than today's commands. Shared rules for Claude Code and Codex are in
[AGENTS.md](../AGENTS.md).

The client also stages dropped files as private attachments, pastes pictures into the compose box (a screenshot, a
browser's copied image, picture files a file manager copied) and sends them inline as Teams does, retains compose
drafts while sends are pending,
opens people search results as chats, starts chats with one person or several from New message (Ctrl+N: a To: line
of people, an optional group name, the chat those people already have shown under it), opens a person's profile card
from their picture or name (a message's sender in a chat or a channel, a 1:1 chat's header, a chat's people, people
search results: the compact card on a rest or a name's click, the full card with its Overview, Profile and
Organization tabs on a picture's click; Chat, a quick message through the outbox and 1:1 audio and video calls from it;
`crates/teams-ui/src/profile_card.rs`), and keeps unread badges in sync with read receipts. Editing message text
keeps its existing file references and cards. Channel menus provide management, notification and section
preferences, email and workflow actions. Calls and meetings support Teams
live captions and spoken-language controls (Alt+Shift+C), with the spoken language changed to the language the
caption service hears (a notice offers Undo); caption text stays in memory and clears on hide or call
end, unless Settings → Calls → "Save live captions of every call" is on: then every call's captions are turned on
(their pane stays as the user has it) and saved in the store as the call's transcript, with nothing sent to Teams
or shown to the others. A saved transcript is linked from its call's end row in the chat (a row of the app's own for a 1:1
call, which Teams posts none for; "Saved on this computer")
and opens in the chat's Recap tab with search, .vtt download, the AI summary and Delete transcript; Teams' own
transcript of the same call wins. Captions can be translated on this computer ("Translate to" in the caption settings) by Claude Code or the Codex
CLI, with any model the tool lists or one typed (by default Claude Haiku or GPT-6-Luna; Settings → Calls → Captions);
the caption text then goes to that tool and its provider. A chat or channel can be read and written in another
language (the header's translation button): its messages are shown translated by the same tools (Settings → General
→ Chat translation), the account's own are sent in the chat's language and shown as written, and the translations
are kept in the store, so a chat opened again is not translated twice. Its last message in the chat list, its new
messages' desktop notifications, its messages found by the search and a reply's quote read in that language too (a
notification waits at most a few seconds for its translation); the language menu filters as you type. One message
can be translated alone, as in Teams: its "More options" → Translation → Translate (T on the selected message) shows
it in the "Translate to" language of the message box, by the same chat translator, until "See original message"; the
store keeps which messages show translated, so they stay so in a later run. See [channel management](protocol/channels.md#managing-an-existing-channel),
[workflows](protocol/workflows.md), and [live captions](protocol/live-captions.md).

## Layout

| path | contents |
|---|---|
| `crates/ngteams` | sole client, account files and startup, selected credential store, lab/read-only modes, build markers and sign-in integration |
| `crates/ngteams-server` | own Teams-compatible server: token and authz endpoints, Postgres/SQLite, fan-out, storage and admin CLI ([server.md](server.md)) |
| `crates/teams-auth` | PKCE, code exchange/refresh, identity checks, authz/skypetokens, sessions and scoped credential brokers |
| `crates/teams-proto` | IDs and service constants, typed API requests and delivery responses, HTTP transport, chat/rich-text models and shared URL/path log shaping |
| `crates/teams-store` | per-account SQLite/WAL stores, migrations, durable outbox and engine locks |
| `crates/teams-trouter` | messaging and calling push sockets, registration, reconnect and typed connection-bound call replies |
| `crates/teams-call` | call state machine and tracking: offers, redelivery/ended rings, acceptance and media links, one call per account |
| `crates/teams-core` | account engines, sync, outbox and retries, calendar/team operations and the cross-account call floor |
| `crates/teams-media` | libwebrtc, relay-only ICE, audio processing, video effects, file/PipeWire/AAudio devices, GStreamer playback and validated SDP adapters |
| `crates/teams-sdp` | Teams' SDP dialect and group media control plane, without a media engine |
| `crates/teams-media-types` | the media's plain types that the settings keep (device kinds, noise levels, stock background keys), without the media |
| `crates/teams-ui` | GPUI views/models over `Core`, rich-text editor/rendering, accounts, calendar, notifications and call windows |
| `crates/teams-app` | the app shell without GPUI, for the desktop and the phone app: the accounts file (its paths given by the host), the forget of an account, the sign-in steps over the host's window, the sign-in bound (hosts, request rules, host gate), an own server's admin calls (Manage users, Manage apps, its first administrator, a password that must change) and the steps of its sign-in screen, the settings file's data and private I/O, AI choices, languages and reaction keys |
| `crates/teams-theme` | the theme catalog without GPUI: the palettes, the seven built-in themes and the appearance choice |
| `crates/teams-l10n` | the interface's languages without GPUI: English (the code's text, the default) and Russian by their English text, plural forms, month and weekday names, the language choice |
| `crates/teams-mobile` | the phone app's facade over UniFFI: the account set (one engine per account), the Microsoft 365 sign-in in a host-gated WebView, the own-server sign-in, the event pull, the errors and the themes; its `uniffi-bindgen` binary (feature `bindgen`) writes the Kotlin bindings; feature `calls` adds the call media and libwebrtc's Android init; feature `test-support` (the qa build only) adds a made-up Entra |
| `mobile/android`, `scripts/build-android.sh`, `scripts/check-android-apk.sh` | the Android app (Gradle, modules `:app` and `:core`, flavors `github` and `play`) over `teams-mobile`, its build and its APK check ([Android app](#android-app)) |
| `scripts/sign-android.sh`, `scripts/test-sign-android.sh`, `scripts/android-release-key.sh`, `packaging/android/` | the release signing of the Android app, its dry run, the script that makes the key, and the committed certificate SHA-256 ([Android signing](ci.md#android-signing)) |
| `crates/teams-ctl` | `ngteamsctl` and the control socket's protocol, socket paths, line codec and client (no GPUI); the app's server is `crates/ngteams/src/ctl/` |
| `crates/teams-log` | private rotated diagnostic files, full debug HTTP/frame records and logger-owned credential redaction |
| `crates/teams-platform` | native private-file creation/permissions, Windows identity, selective process-handle transfer and VM-console guard |
| `crates/teams-signin`, `crates/teams-signin-extension` | in-process host-gated WPE sign-in window and its web-process request guard |
| `crates/teams-wpe`, `crates/wpe-*-sys` | the WPE WebKit engine, its `ngteams-web` worker and generated bindings |
| `crates/teams-wpe-client`, `crates/teams-web-engine` | the app's side of that worker (no WebKit linked) and the choice or download of the engine |
| `crates/teams-mock` | synthetic HTTP/Trouter/calling/media services for tests, dev-dependencies only |
| `crates/proto-lab` | lab config, persistent browser profiles, native token provisioning, captures/holds, scenarios, probes, export and bundle search |
| `crates/ui-sandbox` | private headless Wayland compositor, bus, input, URI opener, optional PipeWire/camera portal and `ui-sandbox-run` controls |
| `crates/fixture-guard` | synthetic-fixture markers and credential/private-data scans |
| `scripts/run-lab.sh`, `scripts/run-personal-read-only.sh` | isolated sending lab sessions and snapshot-based read-only personal sessions |
| `scripts/install.sh`, `packaging/` | user-requested personal release install, desktop entry and icons |
| `docs/protocol/` | protocol observations in our own words and the [endpoint inventory](protocol/endpoints.md) |
| `docs/personal-build.md`, `docs/lab-rules.md` | personal account authorization and the agent's lab run check |
| `spikes/gpui-video`, `tools/`, `vendor/` | standalone experiments, supporting asset tools and patched dependencies |

The native transport uses HTTPS only, no proxy or redirects, and sends each token only to its own service.
Writes are typed requests through the outbox; unknown outcomes are checked and rows are never resent across runs
without `Store::resend`. Trouter replies are typed and bound to the delivery's connection. Call tracking and the
cross-account floor are app behavior, independent of lab configuration.

### WPE WebKit

The sign-in window renders Microsoft's page with WPE WebKit 2.54 or newer. Building the WPE crates needs a development
copy: the distribution's `wpewebkit` (`sudo pacman -S wpewebkit`) locally, ngterm's portable prefix in the release job. The build finds it through the
system's pkg-config (`wpe-webkit-2.0`, `wpe-web-process-extension-2.0`), the binaries load `libWPEWebKit-2.0.so` from
the loader's own path, and the engine starts the package's helper processes (`WPEWebProcess`, `WPENetworkProcess`,
`WPEGPUProcess`) from `/usr/lib/wpe-webkit-2.0/`, where their path is compiled into the library; GStreamer loads its
plugins at run time. `scripts/install.sh` refuses to build without it.

Only the `ngteams-web` worker (`crates/teams-wpe`) links WebKit. `ngteams` uses `crates/teams-wpe-client`, so it starts
without an engine and picks one before each sign-in (`crates/teams-signin/src/engine.rs`): the system's if `ngteams-web
--probe` loads 2.54 or newer of the 2.x series, then a runtime already downloaded to `<data dir>/web-engine/<key>/`,
then a download (`crates/teams-web-engine`). A release build compiles in the runtime's `NGTEAMS_WEB_ENGINE_KEY`, `_URL`,
`_SIZE` and `_SHA256`, and a download is checked against those; setting `NGTEAMS_WEB_ENGINE_URL` when starting the app
replaces the URL only. Builds without pins (development, lab) never download. `ngteams --install-web-engine <archive>`
installs the runtime from a file, under the same checks. Only the worker's command gets a runtime's library, GIO,
GStreamer and injected-bundle paths (`EngineSource`), so the app and what it starts never see them.

A test program that opens a sign-in window serves as its own worker: it calls `teams_wpe::worker::serve_if_asked` first
and pins itself with `teams_wpe_client::worker::pin_worker_path`.

## Third-party UI code

The views are built on [`gpui-component`](https://crates.io/crates/gpui-component) 0.11 (Longbridge's GPUI Kit,
Apache-2.0), the UI kit for `gpui-pre` 0.3.14; it resolves to the workspace's vendored GPUI patch. Its audit (M2 Task 7,
`docs/plans/completed/20261021-native-teams-m2-gpui-daily-driver.md`) found, and `crates/teams-ui/tests/reach.rs` keeps
checking:

- It takes `gpui-pre` with its default features (`x11`, `font-kit`, `windows-manifest`), so the workspace's GPUI has
  them on. In `gpui-pre` 0.3.14 `x11` only lets GPUI name an X11 display it could use and `font-kit` switches nothing;
  the X11 client is `gpui-pre-linux`'s, which stays Wayland-only (`crates/teams-ui/tests/reach.rs` checks it), and
  `ngteams` lab and read-only modes refuse a set `DISPLAY` all the same. `windows-manifest` acts on Windows builds only.
- Its tree for the host holds no HTTP or WebSocket client (`gpui-pre-reqwest` is for wasm only) and only licences an
  Apache-2.0/MIT project can take: MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, 0BSD, CC0, and MPL-2.0 for
  `option-ext`, which a build-time macro of the kit's assets uses (`reach.rs` checks both).
- It starts no thread or process of its own and touches no file in our use: its theme directory watcher
  (`ThemeRegistry::watch_dir`, `notify`) is never called. It reads the reduced-motion setting from the settings portal
  on the bus the app is given (the sandbox's private bus, which has none). The app installs its diagnostic logger
  before startup; third-party payload logging is excluded by the compile-time log cap and the logger's target filter (`reach.rs` checks the app and dependency boundary).
- We don't use its Markdown/HTML text view: message text is rendered from `teams-proto`'s `RichText` only.

No Zed code is in the repo: Zed's UI crates are GPL-3.0 and served as a design reference only. The rest of the UI is our
own, on the kit's widgets and gpui-pre's examples (Apache-2.0).

The kit's `Textarea` is tested on GPUI's test context (`crates/teams-ui/tests/kit.rs`: typing, selection, the
clipboard with plain text only, undo, soft wrap, IME composition, Enter and Shift-Enter) and on the real platform in
the UI sandbox (`crates/teams-ui/tests/kit_window.rs`, which also switches the theme live through a fake settings
portal on the sandbox's bus, and clicks a message's link drawn by our rich text renderer, which goes to the sandbox's
no-op opener). The compose box is our own rich-text editor (`crates/teams-ui/src/editor`, tested in
`crates/teams-ui/tests/editor.rs`), drawn with GPUI's text elements as the renderer draws messages.

## The lab

Three dedicated accounts, a, b and c, live in the company tenant. Before **each live run**, the agent lists every
chat, call and person the run can reach and verifies that all are lab accounts, the approved echo service or the
user's own account. This includes automatic UI actions and scenario follow-ups. The agent applies
[the lab rule](lab-rules.md); the application does not read `lab.toml` or enforce a lab roster.

The browser/capture harness keeps its own configuration, outside the repository:

```toml
# ~/.config/teams-lab/lab.toml (0600); passwords never belong here
# data_dir = "/absolute/lab-data"  # optional; default $XDG_DATA_HOME/teams-lab
[[accounts]]
alias = "a"                      # also b and c, each exactly once
upn = "bot-a@lab.example.com"     # all three in one tenant domain
# mri = "8:orgid:<object-id>"     # recorded after login

# Repeat [[accounts]] for b and c.
[[service_participants]]
name = "echo"
# mri = "28:<captured-bot-id>"

[[contacts]]
name = "me"                     # only the user's own account
mri = "8:orgid:<object-id>"
# upn = "me@example.com"         # optional, for calendar attendee flows
```

| location | contents |
|---|---|
| `$XDG_CONFIG_HOME/teams-lab/lab.toml` | harness accounts, MRIs, service participants, contacts and optional browser data root |
| `<browser data>/chrome/`, `profiles/{a,b,c}/` | checksum-verified pinned Chrome and persistent signed-in profiles |
| `<browser data>/captures/<scenario>/<timestamp>/events.jsonl` | raw recordings; never committed |
| `<browser data>/reference/`, `bundles/`, `chats.toml` | local reference copies, unpacked/indexed bundles and recorded lab chat IDs |
| `<browser data>/auth/<alias>.json` | region metadata for native HTTP probes, never tokens |
| `$XDG_CONFIG_HOME/teams-lab/accounts.json` | password input used by `proto-lab login`, mode `0600`, never committed |
| `$XDG_DATA_HOME/ngteams-lab/<alias>/accounts.toml` | the alias's one provisioned native account, including identity/name/optional `idp_hosts` |
| `$XDG_DATA_HOME/ngteams-lab/<alias>/regions/<oid>.json` | native region metadata written by `proto-lab auth` |
| `$XDG_DATA_HOME/ngteams-lab/<alias>/store/<oid>.sqlite` | native account store and adjacent engine-lock/picture-cache files |
| `$XDG_DATA_HOME/ngteams-lab/<alias>/settings.toml`, `logs/` | app settings and diagnostic logs |
| `$XDG_STATE_HOME/ngteams-lab/<alias>/` | runner holder/broker/app logs, trace and screenshots; retained after stop |
| Secret Service application `ngteams-lab` | native refresh tokens/skypetokens, scoped by account and audience |
| `$HOME/.local/share/teams-lab/live.lock` | fixed shared runner lifetime lock, excluding exclusively locked browser/capture runs |

Absolute XDG homes override their defaults (`~/.config`, `~/.local/share`, `~/.local/state`). Native config and data
for each alias share its `ngteams-lab/<alias>/` directory. Browser `data_dir` does not relocate native files. Account
and store files are private (`0600` in `0700` directories). `accounts.json` uses the shape
`{"accounts": [{"profile": "a", "email": "bot-a@lab.example.com", "password": "<password>"}]}` (repeat for b/c);
real values stay outside the repository.

After the per-run check, provision native lab tokens from a signed-in browser profile with `proto-lab auth a`.
It verifies identity, writes tokens under `ngteams-lab`, and creates the account/region layout above. A provisioning
file failure can occur after tokens are stored; its error is reported. `--no-skypetoken` omits authz and therefore
its region. Passwords are handled by `proto-lab login`, never typed through the runner's control socket.

## Building

The Windows client includes native startup, WebView2 sign-in, Credential Manager storage, private IPC and restart,
WASAPI/Media Foundation devices, Windows Graphics Capture, and toast/tray/taskbar integration. The release workflow
builds and packages the native x64 binaries alongside Linux. The [Windows portability checks](ci.md#windows-portability)
exercise the foundational libraries on Linux and Windows. In a Windows checkout with the repository's Rust toolchain and MSVC C++
build tools:

```powershell
cargo check --locked -p teams-platform -p teams-log -p teams-store -p teams-auth -p teams-ctl --all-targets
cargo test --locked -p teams-platform -p teams-log -p teams-store -p teams-auth -p teams-ctl
```

For native Windows debugging, the dedicated `win11` VM's console is the Windows UI sandbox, as authorized for the
port; lab/test GUIs must stay there, with isolated lab identities and the [Windows runner](#windows-vm-runner).
The native runner isolates lab identities in that console. Linux builds and runs through the runners below.

Agents build runnable `ngteams` only through the lab runner:

```sh
scripts/run-lab.sh --build-only  # normal debug build in target/lab; opens no account, broker or window
cargo build -p proto-lab --target-dir target/lab  # browser/protocol tool, not the client
```

The runner sets `TEAMS_LAB_BUILD=1` and removes `TEAMS_PERSONAL_INSTALL` from that build environment. A lab-marked
binary runs only in explicit lab mode; an installed build may also select lab mode. The install marker remains
required for other app/broker modes. Binaries built with `test-support` refuse to run. Cargo unifies dev features
for tests/`--all-targets`/`--all-features`, so use the normal runner build for live work, not a test executable.
The workspace's default members exclude `ngteams`; never use `cargo build -p ngteams` as an agent shortcut.

The personal release is built and installed with `scripts/install.sh` **only when the user requests it**.
It installs under `~/.local`, starts nothing and requires the user's own first sign-in. See
[the personal-build guide](personal-build.md).

`teams-media`'s calls run on libwebrtc, through LiveKit's `libwebrtc` bindings: a clean build downloads LiveKit's
prebuilt static libwebrtc (about 150 MB, `webrtc-linux-x64-release`) from GitHub, or takes the one `LK_CUSTOM_WEBRTC`
names. A call's H.264 is encoded in software (OpenH264). NVIDIA's NVENC and NVDEC stay out:
the bindings build them only when `CUDA_HOME` (or `/usr/local/cuda`) holds CUDA's headers, so leave it unset for this
build. NVIDIA's decoder library hangs the process at exit while a decoder is still alive.
Its PipeWire binding needs libpipewire's headers and `clang` for `bindgen`.
PipeWire reach is selected at run time: desktop for the user's normal app, sandbox for lab/test runs.
Read-only mode opens no media devices. Native call-device discovery runs on its own thread, so it cannot delay
account engines or the first window. Settings → Calls and devices shows "Preparing media…" until discovery finishes;
a call started meanwhile waits before its media setup and signaling. If discovery fails, calls stay unavailable for
that app run and chats keep working. On Linux, a PipeWire server that isn't there yet is not a failure: calls stay
unavailable until it starts, then become available without a restart.

On Android, the calls build of the phone library (`teams-mobile` with feature `calls`) links `teams-media` without
GStreamer and the effects (its features `gstreamer` and `effects`, which every desktop crate turns on). Its microphone
and speaker are AAudio's (`devices::android`), with the voice-call preset that gives the platform's echo cancellation.
The engines do not get calls yet: the facade does not give them these devices, so the calls build only links the call
media and initializes libwebrtc.
The library links LiveKit's prebuilt Android libwebrtc (`webrtc-android-arm64-release`, `webrtc-android-x64-release`,
one `LK_CUSTOM_WEBRTC` for each ABI when you give a local one). Build it with `cargo ndk -t arm64-v8a -t x86_64 -P 29
build --profile android -p teams-mobile --lib --features calls`. The library's build script links it with 16 KB pages.
The app must load it with `System.loadLibrary("teams_mobile")` before the first FFI call: its `JNI_OnLoad` initializes
the platform's TLS verifier and, in the calls build, libwebrtc. The library's build script also keeps and exports
libwebrtc's `Java_livekit_org_webrtc_*` JNI functions. Every APK (chats and calls) must hold the verifier's Java part:
the `rustls:rustls-platform-verifier` Maven package from the crate's Maven repository, at the version of
`rustls-platform-verifier-android` in `Cargo.lock` (the crate's README has the Gradle setup), and the ProGuard rule
`-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }`. Without it the library loads, but every
HTTPS request and the Trouter socket fail at the certificate check. The calls APK must also hold libwebrtc's Java
classes (`libwebrtc.jar` of the same archive) and the ProGuard rule `-keep class livekit.org.webrtc.** { *; }`: the
native code finds these classes only through JNI. A failed load writes its cause to logcat (tag `teams_mobile`).
Without `libwebrtc.jar`, libwebrtc's own init stops the process at the load, with libwebrtc's fatal log and no
`teams_mobile` line.

A video a message carries is played in its card by the system's GStreamer (`teams-media`'s `player`: `playbin` on an
`appsrc` the engine feeds, its frames and sound to appsinks, the sound on the device seam's speaker). The build needs
GStreamer's development files (`gstreamer`, `gst-plugins-base`, through `pkg-config`); playing needs the plugins for
the video's format at run time: `gst-plugins-base` and `gst-plugins-good` (MP4, playbin's converters) and
`gst-libav` (H.264, AAC and most other codecs). Only software video decoders are used (making a hardware one probes
the GPU's drivers, which can take seconds). A video whose picture no installed plugin decodes says so in its card and
offers the browser; one whose sound none decodes plays silently.

## Android app

The Android app in `mobile/android` is a Gradle Kotlin DSL project with a version catalog
(`gradle/libs.versions.toml`) and two modules:

- `:core` holds the Kotlin bindings of `teams-mobile` and `libteams_mobile.so` for `arm64-v8a` and `x86_64`. The
  bindings load the library through JNA. Both are generated under `core/generated` (outside `build/`, so a Gradle `clean`
  keeps them), and nothing generated is committed.
- `:app` is the Compose app. `NgTeamsTheme` takes a theme of the facade (`themes()`, `Mobile.activeTheme`) and maps
  its palette onto Material 3. The tokens that Material 3 has no slot for go into `LocalTeamsPalette`. The keys are
  the keys of the desktop. The flavor `github` gives the APK of the GitHub release, which updates itself from the
  latest release (`app/src/github`, [Android signing](ci.md#android-signing)). The flavor `play` gives the
  bundle of Google Play. Its `check` fails if its manifest asks for `REQUEST_INSTALL_PACKAGES`. The Play build has no debug
  variant.

The app process (`NgTeamsApplication`) loads `libteams_mobile.so` with `System.loadLibrary` before the first call of
the bindings. JNA loads the library with `dlopen`, which does not call `JNI_OnLoad`, and the TLS verifier of the
platform (`rustls-platform-verifier`) gets the context of the app only in `JNI_OnLoad`. The Java part of that verifier
is the Maven artifact `org.rustls:rustls-platform-verifier` from the Maven repository of the crate on GitHub. `:core`
takes its version from the `rustls-platform-verifier-android` entry in `Cargo.lock` (the root build script sets it).
Its manifest adds a network security config, which permits cleartext HTTP only to the hosts of the revocation lists of
certificate authorities.

The facade seals the tokens with `SealingPlatform`: AES-256-GCM under one key in the Android Keystore (StrongBox if
the device has it, no user authentication, so tokens renew while the screen is locked). If the Keystore loses the key or
the key becomes invalid, the tokens do not open and the accounts show signed out. The next sign-in makes a new key. On
Android 13 and later, a failure that the Keystore marks as transient does not replace the key: the seal fails, and the
key stays for the tokens of the other accounts. A seal tries the same key again 250 ms after any other failure of the
key, and a second failure replaces the key (at once if the key is permanently invalid).
Backup and device transfer exclude all files of the app.

The sign-in form asks first where the account is, as the desktop does: "Microsoft 365" (the default) or "Own
server".

The Microsoft 365 sign-in is the desktop's (`teams_app::signin`): the work account, then Microsoft's page in the sign-in
window of the app, `SignInActivity`, the only WebView of the app (`crates/teams-mobile/src/microsoft.rs`). The page's
network goes only through the desktop's host gate (`teams_app::signin_bound::egress`) on loopback. The WebView takes
the gate as its proxy (androidx.webkit `ProxyController`, with no implicit bypass) while the window shows, and the gate
opens tunnels only to Entra's sign-in hosts and the account's identity provider hosts on 443. The WebView asks the
facade about each request and each navigation (`MicrosoftSignIn::decide`). The desktop's rules decide
(`teams_app::signin_bound::page`), and each decision goes to the diagnostic log without query values. The redirect hops
of a subresource get only the host gate (`docs/backlog/android-sign-in-guard-redirects.md`). A refused request
gets an empty 403. The redirect to the `nativeclient` URI is caught before it loads, and the facade redeems its code.
JavaScript interfaces, file and content access, other windows, downloads, geolocation, every permission request and
service workers are off. Each sign-in has a WebView profile of its own, deleted after it (without the profile feature
of the WebView, the cookies and web storage are cleared before and after). Before the page's own scripts, each frame
runs the desktop's page script (`teams_app::signin_bound::page::PAGE_SCRIPT`), which removes WebRTC, WebSockets and
workers. A WebView without the proxy feature or the document-start script feature fails the sign-in. The close button and the back gesture close the page, and the sign-in stores nothing. A page that does
not load, also for a certificate that the system does not trust, shows the desktop's words. A phone cannot edit
`accounts.toml`: when the page went to an identity provider host off the bound, a dialog names the host. "Add and
continue" adds it to the account's `idp_hosts` (`Mobile::add_idp_host`, only the host that the last sign-in refused)
and starts the sign-in again. "Don't add" shows the refusal without a file path. A sign-in that stores nothing leaves
no entry that no sign-in named; an entry that the user added a host to stays, signed out, with the host. When an account runs, the app starts one catch-up: without a push channel, the engine
catches up only when asked. If the chat service does not answer and the list is empty, the pane shows "We couldn't
load your chats" with "Try again", not "No chats yet".

The own-server sign-in is the desktop's: the address, the user name, the password and an optional certificate
authority file from the file picker of the system. The app keeps a copy of that file in `files/config/certificates`.
The address of a new server shows the form of the first administrator, and a password that must change shows the form
of a new password. The rail of the accounts is the desktop's: "+" adds an account, a tap shows another account, and
the menu of the shown account has "Sign out" (the account stays, signed out) and "Sign out and remove".

The pane of a running account shows its chats, as the desktop's chat list shows them: "Favorites" (while it has
any) and "Chats", each row with its avatar (the initials of a face in the desktop's colours, a group chat's two faces,
a meeting's calendar), the presence badge of a 1:1 chat, the name (bold while unread), the time, the preview line and
the unread count. The rail shows the unread total of each account that does not show. A row opens its chat over the
accounts, read only: the header with its avatar, name and presence; the messages with day separators, the "New
messages" divider and each sender's group; the sanitized rich text of each message; pictures through the engine's
download path; older messages as the list nears its top; "Jump to newest"; and the typing line. While the chat shows
at its newest message, the read receipt goes (if its switch of the first run is on). The facade makes the rows, the
items, the words and the times (`AccountSession::chats`, `AccountSession::open_chat`, `teams_app::chat_text`), and a
message's rich text comes as flat blocks of styled spans (`teams_mobile::rich`): the app only draws them. A change of the
account reads the list and the open chat again. The box of each chat keeps its draft (its text, formats, and reply or
edit) while another chat or the list shows and over a new activity, in memory only, as the desktop's box does
(`KeptDrafts`).

The minimum is Android 10 (API 29), the target SDK is 36 and the compile SDK is 37. Build it with JDK 21, the
Android SDK (default `~/Android/Sdk`, or `ANDROID_HOME`), its NDK (`ANDROID_NDK_HOME`, default the newest one under
the SDK), the two Rust targets (`aarch64-linux-android`, `x86_64-linux-android`) and `cargo-ndk`. Use the Gradle
wrapper. Do not use a global Gradle.

```sh
scripts/build-android.sh                       # the Rust facade, its bindings, then :app:assembleGithubDebug
scripts/build-android.sh check                 # the facade and bindings, then ktlint, detekt, Android Lint and the JVM tests (no APK)
scripts/build-android.sh --profile dev check   # a fast debug build of the library
scripts/build-android.sh --no-gradle           # only the library and the bindings
scripts/build-android.sh :app:assembleGithubRelease  # the shrunk release APK (unsigned)
scripts/check-android-apk.sh mobile/android/app/build/outputs/apk/github/release/app-github-release-unsigned.apk
```

`scripts/build-android.sh` runs these steps:

1. cargo-ndk builds `libteams_mobile.so` for both ABIs at API 29 with the `android` profile (`opt-level = "s"`, LTO,
   stripped). The libraries link with 16 KB pages (`-z max-page-size=16384`), as Google Play wants for Android 15.
2. The host build of the crate's `uniffi-bindgen` (feature `bindgen`) writes the Kotlin in library mode. This build
   also gives the host `libteams_mobile.so` in `target/debug`. The JVM tests load it through JNA
   (`-Pngteams.hostLibDir`), so the tests and shots use the real theme catalog.
3. Gradle runs in `mobile/android` with the given tasks and options.

The JVM tests run on Robolectric. The shot tests write Roborazzi shots of each screen for each of the seven themes
into `app/src/test/screenshots`: the first run (`start_<theme>.png`, `first-run-unsaved_<theme>.png`), the sign-in
forms (`sign-in*_<theme>.png`, `sign-in-microsoft_<theme>.png` for Microsoft 365, `sign-in-ms-host_<theme>.png` for
the dialog that adds a refused host), the sign-in window over Microsoft's
page (`ms-page-loading_<theme>.png`, `ms-page-failed_<theme>.png`), the accounts with their rail, their menu and a signed-out account
(`accounts*_<theme>.png`, `account-menu_<theme>.png`), the chat list (`chats_<theme>.png`, `chats-empty_<theme>.png`,
`chats-failed_<theme>.png` when the chat service did not answer),
an open chat (`chat_<theme>.png`), the header of a muted chat (`chat-header-muted_<theme>.png`), and the writes of a chat:
a formatted draft, a draft with a list and a quote, the mention picker, a reply and an edit in the box
(`composer-*_<theme>.png`), a message's sheet, the reaction picker and the question before a delete
(`message-sheet_<theme>.png`, `reaction-picker_<theme>.png`, `message-delete_<theme>.png`), New message
(`new-chat_<theme>.png`), and the teams: the Teams tab (`teams_<theme>.png`), a channel's posts
(`channel_<theme>.png`), a post's thread (`thread_<theme>.png`) and the mention picker of a channel
(`channel-mention_<theme>.png`). `test` and `check` run the unit tests of the debug variants
only. The release variants have unit tests only because the Compose Preview tasks of AGP need them. A plain test run compares the shots with these goldens. After a
change to what the app shows, record them again with `scripts/build-android.sh :app:recordRoborazziGithubDebug`,
look at each shot, and commit them.

`scripts/check-android-apk.sh` checks an APK. It runs `zipalign -c -P 16 4` and `llvm-readelf` on each native library
for the 16 KB pages, and it compares the sizes with the budget. A library that is not a readable ELF file or has no
LOAD segment fails. A zipalign failure names each entry that is not
aligned. A file that is not a zip stops the script with exit code 2. The budget applies to the release APK, which R8
shrinks. It is 35 MiB for the APK and 18 MiB for each
library (`APK_BUDGET_MB`, `LIB_BUDGET_MB`). The `android-app` job of the [Android check](ci.md#android-check) runs
both scripts.

On a host with little free RAM, keep Gradle small and limit cargo:

```sh
CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0 nice scripts/build-android.sh --no-daemon --max-workers=2 check
```

`gradle.properties` gives the Gradle JVM 2 GiB (`-Xmx2g`). If a daemon runs, stop it with `./gradlew --stop` in
`mobile/android`.

### Emulator e2e tests (`scripts/android-e2e.sh`)

`scripts/android-e2e.sh` runs the instrumented tests of `app/src/androidTest` on an emulator of the host. They run on
the `qa` build type: a debuggable build with the application id `com.nickalie.ngteams.qa`, so it never replaces
another build of the app. Only the `github` flavor has it, and no release builds it. Its self-update is off,
because its version name (`-qa`) is not a release version.

```sh
scripts/android-e2e.sh                 # build the qa APKs and the harness, then boot, install and test
scripts/android-e2e.sh --no-build      # use the APKs and the harness of the last build
scripts/android-e2e.sh --timeout 1200  # the limit of the whole run in seconds (default 1800)
scripts/android-e2e.sh --class FirstRunE2eTest --class MicrosoftSignInE2eTest  # only these classes, in the fixed order
```

The script does these steps:

1. It takes a host lock (`flock` on `/tmp/ngteams-android-e2e.lock`), so only one run occurs on the host at a time.
   The lock is the same for each user and each AVD home, because the console port and the adb server are too.
2. It builds the harness (`cargo build -p teams-mobile --example android_e2e_harness`) and the qa APK and its test
   APK (`scripts/build-android.sh --no-daemon --max-workers=2 :app:assembleGithubQa :app:assembleGithubQaAndroidTest`).
   It sets `CARGO_BUILD_JOBS=2`, `CARGO_INCREMENTAL=0` and line-table debug information if the caller did not.
3. It stops with a plain message if the host has less than 3 GB of available RAM (`MemAvailable`).
4. If the AVD `ngteams-phone` does not exist, it creates it from `system-images;android-36;google_apis;x86_64` in
   its own AVD home, `~/.local/share/ngteams-android/avd` (`NGTEAMS_AVD_HOME`). The AVD has 2 GB of RAM, 2 cores and
   a 2 GB data partition.
5. It boots the AVD headless on its own console port (`NGTEAMS_E2E_PORT`, default 5580): no window, no audio, no
   boot animation, no snapshot, and with its data wiped. It never touches other AVDs or emulators. If an emulator of
   another AVD uses the port, the script stops.
6. It starts the harness and maps the ports of the harness into the emulator with `adb reverse`, so the origins stay
   `127.0.0.1` on the device.
7. It installs the two APKs and runs each test class in an instrumentation run of its own, in a fixed order.
8. On exit (also after a failure, an interrupt or the timeout), it stops the harness, removes the port maps, and
   stops the emulator that it started. An interrupt or the timeout also stops the build, the install or the test
   class that runs at that time. The cleanup starts at once and a second interrupt does not stop it. If the run started the adb server and no other device uses it, it stops the
   adb server too.

The harness (`crates/teams-mobile/examples/android_e2e_harness.rs`) is a host tool. It is an example of the crate,
so it builds with the dev-dependencies of the crate and never goes into the app. It starts an own server
(`ngteams-server` in-process on SQLite) behind TLS with a certificate of a made-up certificate authority (`rcgen`).
The server has an administrator, two made-up users, a made-up user whose password must change, a 1:1 chat with
two messages, a group chat ("Made-up history") with 230 messages, more than one page of the chat service, and a team
of the peer ("Made-up Team") with the user on it, its channel "Plans" and in it a post with one reply, its private
channel "Made-up Private" with the user in it and its channel "Made-up Later" that the user hid. Two more teams of the
peer have the user on them: "Made-up Other Team", and "Made-up Quiet Team", which the user hid. It
starts a second own server with no administrator and makes its setup code. The harness also starts
the mock chat service of `teams-mock` and its Trouter for the Microsoft paths, and a made-up Entra behind TLS with a
second made-up certificate authority (`tests/support/fake_entra.rs`): an authorize page, a sign-in form, a token
endpoint that checks the PKCE verifier, and an authz. Its page for the account `STAY` waits, its page for
the account `FEDERATED` goes to `idp.example.test` on the same port (off the bound until the user adds the host), and
its page for any other account sends its form
at once. Its identity provider page on `idp.example.test` sends the form back to the made-up Entra. The test bound of
the qa build reaches each of its hosts on `127.0.0.1`, so the gate needs no DNS name for that host. Its token endpoint refuses each code of the account `TOKEN_REFUSED`. Its authz names its own origin for the chat
service, and it sends those requests on to the mock chat service: the account `MS_USER` is the mock's account a,
so its chats load from the mock. Its form sends `locked=1` only when the page script ran, and its `/login` refuses a form without it. Each page also asks for a picture on a decoy port off the bound, which counts the connections that reach it.
Only the qa build can sign in there: `scripts/build-android.sh` builds the test-support library (`teams-mobile` with
feature `test-support`, x86_64 only) for a qa task into `core/generated/jniLibs-qa`, and the other builds refuse to run
on it. It writes the origins, the CA files,
the users, the password, the setup code and its control port to a ready file, and it stops when the script asks or
when the script ends. Through the control port (plain TCP on loopback, mapped into the emulator), a test makes the
made-up peer act, one line for each action. In its 1:1 chat: `send <text>`, `picture <caption>` (a made-up PNG after
the caption), `type`, `rich` (a message with each kind of rich text), and `edit <text>` and `delete` (on the last message
that `send` sent). `chats <n>` makes `n` new group chats with one message each, `rename <topic>` names the history chat
again, and `mute` mutes the 1:1 chat for the user, from a second client of the user. `react <key>` sets the peer's
reaction on the message that the last check found. `post <text>` posts in "Plans", and `reply <text>`
replies to the harness's post there. The own server's origin names a
gate in front of it: `block` cuts each connection and refuses new ones, as a network that goes down, and `unblock`
opens it again. `decoy` answers `ok <n>`: the connections that reached the decoy port. `chatsvc down` makes the
made-up Entra's chat service answer 503, and `chatsvc up` makes it answer again. The `seen` lines check a write
of the user at the peer's client: the harness syncs the peer and looks
again for up to 45 seconds per wait. In the 1:1 chat, `seen <html>` waits for a message whose content holds the text,
`seen-mention`, `seen-reply` and `seen-edited` for one that also mentions the peer, is a reply or is edited,
`seen-deleted` for the deletion of the message that the last check found, and `seen-reaction <key>` and
`seen-no-reaction <key>` for the user's reaction on the last message that `send` sent. `seen-once <html>` waits for
the message, then waits 10 seconds more and fails if two messages hold the text. `seen-chat <topic>|<html>` waits for
a chat of that name with that message. `seen-own <html>` waits until a chat of the user's second client has a message
that holds the text. In "Plans", `seen-post <html>` waits for a post (not a reply), `seen-thread-reply <html>` for a
reply in the thread of the harness's post, `seen-channel-mention <html>` for a post (not a reply) that mentions the
channel as a channel (`mentionType` `channel`), `seen-team-mention <html>` for one that mentions the team as a team
(`mentionType` `team`), and `seen-post-mention <html>` for one that mentions the peer. The harness answers `ok` or `error <why>`. All data is synthetic and stays on loopback. The tests
get these values as instrumentation arguments (the PEM files, the password and the topic of the history chat in
base64).

The tests run in this order, and each class goes on from the app data of the class before it:

- `FirstRunE2eTest`: on an app with no data, the first-run screen shows. "Confirm" shows the sign-in.
- `SignInFormE2eTest`: "Show password" goes on and off and keeps the password. "Choose file" keeps a copy of a PEM
  file, and "Remove file" clears it. A short file name shows in full, a long one shortened. A file over 1 MiB is
  refused. A file that is not a PEM file stops the sign-in with an error that names the CA field, above the keyboard.
- `RotationFirstE2eTest`: a new activity (as after a rotation) keeps the typed values and the CA file of the first
  sign-in.
- `SignInErrorsE2eTest`: a wrong password, a server that only the test certificate authority trusts (without the CA
  file, the TLS verifier of the platform refuses it), and a server that does not answer. Each shows the error of the
  desktop and stores nothing.
- `TwoAccountsE2eTest`: two users of the own server sign in, with the test certificate authority in the CA field.
  The test answers the file picker of the system with Espresso-Intents. The rail switches between the accounts.
- `RelaunchE2eTest`: in a new process, both accounts are still signed in: the facade opens their tokens, which the
  key in the Android Keystore sealed.
- `LaterSignInE2eTest`: "Cancel" and the back gesture close a later sign-in. The form of the first administrator
  refuses an empty setup code and a wrong one. "Back" and the back gesture go from the other forms to the sign-in form.
- `RotationLaterE2eTest`: a new activity keeps a later sign-in open with its values, and keeps the form of a new
  password.
- `FirstAdminE2eTest`: the address of the second server shows the form of the first administrator. The setup code
  creates the administrator, which signs in.
- `NewPasswordE2eTest`: a user whose password must change gets the form of a new password, then signs in.
- `SignOutE2eTest`: "Sign out" keeps the account signed out until it signs in again. "Sign out and remove" takes it
  off the rail and the device.
- `LostKeyE2eTest`: the test deletes the key in the Android Keystore. In a new process, each account shows signed
  out, and a sign-in again works with a new key.
- `ChatsE2eTest`: the chat list shows the 1:1 chat with the peer, unread. A message of the peer comes live into the
  list and into the open chat, a picture of the peer shows, and the peer's typing shows. The chat opened clears its
  unread count. The history chat loads its older messages up to "This is the beginning of the chat".
- `ChatScenariosE2eTest`: each kind of rich text shows, and a link opens its address. An edit and a delete of the peer
  show in the open chat. A rotation keeps the open chat, and the back gesture closes it. A long list scrolls, and a new
  message moves its chat to the top. The second account has its own list. A muted chat leaves the rail's unread count
  and shows the crossed-out bell in its row and its header. A rename of a group chat shows in the list and the header.
- `ChatsRestartE2eTest`: in a new process, the chat list shows within 3 s (from the store or from a quick catch-up:
  the server stays on).
- `ChannelsE2eTest`: the Teams tab shows the harness's team and "Plans". The channel shows the harness's post with
  "1 reply", and a new post of the peer comes live. A post from the box reaches the peer, and so does a mention of
  the channel from the picker, as a channel mention. The post's "1 reply" summary opens its thread, a reply there reaches the post's
  thread at the peer, and "Back" shows the channel again.
- `TeamsScenariosE2eTest`: the teams show in their order, the hidden team only under "Hidden teams" and the hidden
  channel only on "See all channels". The private channel has its lock, and a team folds. A new post of the peer
  makes the channel and its team bold until the channel shows, and a new reply of the peer raises the reply count. A
  channel and its thread keep their own drafts over "Back", a rotation and another channel. The Chat tab still works
  beside the Teams tab. The picker of a channel offers the people, then the channel, then the team, and a mention of
  the peer and of the team reach the peer. The class takes shots of the new screens in the light, dark and
  high-contrast themes, and it ends in a thread.
- `TeamsRestartE2eTest`: in a new process, the Teams tab shows the teams, the channel stays read, the channel shows
  its posts, the thread its replies, and "Back" goes from the thread to the channel.
- `ComposerE2eTest`: plain and bold text, an @mention from the picker, a reply, a reaction from the sheet, its chip
  and the reaction picker, an edit and a delete of the user's message. Each write reaches the peer. New message makes
  a group chat of Sam and Casey with a name and its first message, and opens it.
- `ComposerScenariosE2eTest`: italic, code, a link and an emoji reach the peer, and a sent message shows before the
  server answers. The sheet of the peer's message has no Edit and no Delete. A chip counts the reactions of each
  person and shows a skin tone. New message to one person opens a new 1:1 chat, and to Sam opens the chat that
  exists. A message sent while the gate is closed shows "Waiting to send", and after `unblock` the peer gets it
  once. The keyboard keeps the newest message in view. A rotation and the back gesture keep the draft in the box.
  A bulleted and a numbered list, a quote, a link from Insert link and an emoji from the picker reach the peer.
- `ComposerToolsE2eTest`: an edit of a list and of a quote loads them back in the box. Enter on an empty item or
  quote line ends the list or the quote. Insert link stays off for a bad address, shows a link to change, and removes
  it. The bar, Insert link and the emoji picker show in the dark theme (night mode of the system).
- `ComposerDraftsE2eTest`: a rotation and the back gesture keep the marks, the format bar, a reply and an edit, and
  each still goes to its message. The drafts of two chats and of two accounts stay apart. "Sign out and remove"
  takes the drafts of the account away, and the test then signs Sam in again.
- `QueuedSendE2eTest`: the gate blocks the server, and a message sent then waits in the outbox under its bubble. The
  class ends, and its process ends with the message unsent.
- `QueuedSendRestartE2eTest`: in a new process with the gate open, the chat shows the message that the earlier process
  left, with "Send again". The outbox sends a row that an earlier process left only on this tap, so that a post that
  may have arrived does not go twice. After the tap, the peer gets the message once.
- `MicrosoftSignInE2eTest`: the Microsoft 365 sign-in against the made-up Entra. A page that does not load says so,
  and its close stores nothing. A page that goes to its identity provider is refused, and the close asks to add the
  host; "Don't add" names it and stores nothing. A sign-in catches the redirect, and the account shows with its
  tokens sealed by the Keystore key and its chats from the mock. No request of the
  pages reaches the decoy port.
- `MicrosoftSignInScenariosE2eTest`: the choice and the work account check show the desktop's texts. A refused
  identity provider host goes to the app log as a deny. "Add and continue" starts the sign-in again with the host in
  the bound: the page goes to the identity provider page of the made-up Entra on that host, and the sign-in finishes. A failed token answer ends
  with the desktop's text and no account. A rotation keeps the window and its page.
- `MicrosoftSignInRestartE2eTest`: in a new process, the Microsoft account and an own-server account show side by side,
  each with its chats.
  A sign-in window that the system starts again after a process death closes at once and stores nothing. Neither
  logcat nor the app log holds a code or a token of the made-up Entra.
- `MicrosoftChatsFailedE2eTest`: the Microsoft account signs in again while the chat service is down. With no rows,
  its pane shows "We couldn't load your chats" and "Try again". "Try again" loads the chats when the service answers.
- `HarnessReachE2eTest`: from the device, the own server answers `/health/live` over TLS with the test certificate
  authority, the system trust fails its TLS handshake, so only the test certificate authority trusts it, and the mock
  service answers HTTP.
- `MicrosoftSignInCertificateE2eTest`: a page whose certificate another certificate authority signed ends with the
  desktop's text and no account.

The logs go to `target/android-e2e/`: the build logs, `harness.log`, `emulator.log` and the output of each test
class (`<class>.txt`). After a failure or the timeout, if the emulator runs, the script also keeps
`logcat.txt` and a screenshot (`failure.png`). A failure before the boot (for example in the build) has neither. The
shots that the tests take (`shot()`) go to `qa-shots/`.

The composer tests click a node through `tap()`. It first waits until the window of the node has the focus and the node
stays in one place. Then it sends the click action of the node, as TalkBack does, not a touch, and waits until Compose
is idle: the test clock runs the write of the click only then. A modal sheet and a list take a touch for their drag
while they animate or scroll, and the click is then lost. `longPress()` still touches the message bubble, and then waits
for the sheet. A text action (`typeIn()`, `typeAtCursor()`) waits for the keyboard if the system shows one. The GitHub
runner shows it. On the AVD of the host, the hardware keyboard hides it.

The `android-app` job of the [Android check](ci.md#android-check) runs the same script on the KVM of the GitHub runner.

## `proto-lab`

The protocol tool uses recorded browser sessions and explicit capture holds. A hold pauses and fails only its
matching request/frame so a scenario can record the shape without sending it. Current and legacy queued held
messages stay held on later sessions. There is no browser write policy or membership gate; the agent's per-run
lab check is required before navigation or interaction.

`login`, `status` and `auth` run headless; agents also give `run` its `--headless` flag. Use only one browser per
profile and hold the fixed live lock **exclusively** around browser/capture work, with an outer timeout. A browser
run and native aliases must not share that lock concurrently. `chrome`, `bundles` and `export` can work without a
lab config; an invalid config is reported.

```sh
proto-lab chrome install
proto-lab chrome path
proto-lab login a [--timeout 300]
proto-lab status [a b c] [--timeout 120]
proto-lab auth a [--audiences] [--no-skypetoken] [--timeout 120]
proto-lab probe chat a [--with b] [--save <name>]
proto-lab probe thread a [--save <name>]
proto-lab probe profile a
proto-lab probe teams a
proto-lab probe object a <id> [--save <name>]
proto-lab run <scenario> --headless [--timeout 180] [--call <step>]
proto-lab export <capture> <name> [--strict]
proto-lab bundles import <msix>
proto-lab bundles search <regex> [--kind url|host|route|method] [--version <v>]
proto-lab service-mri echo <mri>
```

`login` uses the password input outside the repository, records its steps in `status-<alias>.json`, and records the
account's MRI. If a stale Microsoft session makes the main frame load Entra's `/reprocess` page again and again (five
times in a row) before anything was typed, `login` deletes that profile's cookies and site data of the sign-in hosts
one time, never those of a parent domain (state `sign-in-cookies-deleted`) and opens Teams again for a full sign-in. A second loop, or one after the email went
in, stops the run. `login` also stops when Microsoft says it knows no account of the email, and a run that times out
names the error Entra redirected back with, such as `login_required AADSTS500341` (the account was deleted from the
directory), without its description, and the last authz status. `auth` uses the profile's existing sign-in, catches Entra's native redirect, then exchanges and
refreshes tokens in Rust; it never types a password. A profile needing interaction is reported for `login`.
Probes make plain HTTP GETs with the account's tokens and print outlines/claims, never response bodies or tokens.
`run` exits non-zero when its goal is not reached or capture setup fails. Captures are raw private lab data.

| scenarios | purpose |
|---|---|
| `load`, `search` | web load and title-bar suggestions/results |
| `ab-chat`, `ab-chat-full`, `abc-chat`, `chat-shapes`, `abc-everyone` | messages, edits, reactions, quotes, typing, group creation and mentions; explicit holds where shapes are captured |
| `ab-image`, `ab-file` | synthetic uploads held for shape capture |
| `ab-trouter`, `ab-trouter-quiet` | push capture; quiet variant holds `user.activity` frames |
| `echo-call`, `ab-call`, `abc-call` | browser echo, 1:1 and group call captures; `--call` chooses the step (`--call steps`: once the call is up, the caller's page is driven over `PROTO_LAB_STEPS_SOCKET` with `team-manage`'s steps, a callee's by a step that starts `@b ` or `@c `; `PROTO_LAB_STEPS_BYSTANDERS=c` also loads c's page, not called, for steps such as a consult or an add) |
| `ab-meeting`, `ab-meeting-join`, `meeting-steps` | scheduling, pre-join and step-controlled meeting captures |
| `channel-create`, `team-manage` | held channel/team writes; team sending requires explicit scenario configuration. `team-manage` is also how an agent looks at a feature in browser Teams before building it: steps over `PROTO_LAB_STEPS_SOCKET` (`go`, `click`, `point`, `xy`, `wheel`, `type`, `insert`, `press` (`enter`, `escape`, `tab`, `ctrl+f`, `up`, `down` and more), `js`, `shot`, `seen`, `hold`, `size` (`size <width> <height> [zoom]`: the window and the browser zoom), `quit`) |
| `own-presence-activity`, `own-presence-endpoint`, `own-presence-both`, `own-presence-manual-held`, `own-presence-manual` | compare activity/presence paths, with the requested capture holds |

Every capture attaches the page's dedicated, shared and service workers before they run, and records and holds
their requests as it does the page's: the web client makes its chat and middle-tier calls from a dedicated worker. A
`seen` line is `<method> <url> -> <status | failed <error> | pending> from <target>`, where the target is `page`,
`worker`, `shared_worker`, `service_worker`, `iframe`, `browser` or `unknown target`; a held request shows
`failed net::ERR_BLOCKED_BY_CLIENT`.

Protocol details and scenario controls are in [the protocol notes](protocol/).

## `ngteams`

### Lab runs (`scripts/run-lab.sh`)

After the per-run lab check and native provisioning, start each alias through the runner. These are live tenant
sessions, so run only the accounts and interactions already checked:

```sh
scripts/run-lab.sh a --pipewire --timeout 1800
scripts/run-lab.sh b --pipewire --timeout 1800
scripts/run-lab.sh a --shot chats
scripts/run-lab.sh a --key ctrl+k
scripts/run-lab.sh a --type '<lab chat name>'
scripts/run-lab.sh a --click 300 200
scripts/run-lab.sh a --clipboard image/png shot.png text/plain note.txt
scripts/run-lab.sh a --windows
scripts/run-lab.sh a --status
scripts/run-lab.sh a --stop
scripts/run-lab.sh b --stop
```

The broker runs outside each sandbox and serves only its one configured account in `ngteams-lab` with `get`, `put`
and `delete`. The app runs inside the private compositor/bus; `--pipewire` adds private audio/video devices.
An alias selects one account directly, allows normal sending and sign-out/forget, and offers no add-account prompt.
Lab windows require the sandbox compositor with `DISPLAY` unset; lab paths overlapping personal data/config are refused.

Each alias has an exclusive lock in `<state>/ngteams-lab/.locks/`; live holders share the fixed legacy live lock so
several aliases can coexist. The build happens before acquiring the shared live lock. The detached holder keeps
both lifetime locks through cleanup. The deadline defaults to 1800 seconds (`--timeout` overrides it) and requests
ordered TERM shutdown. A stuck holder keeps its locks and diagnostic state until cleanup finishes. Stop retains
account files, stores and logs. `--shot` captures a window, `--screen <name>` the whole output; `--key`, `--type`,
`--click`, `--windows` and `--status` address only that alias. Never type credentials through `--type`.

**Own-server aliases** (`srv-a`, `srv-b`, `srv-c`) are synthetic users on an own server: `scripts/run-lab.sh srv-a`
builds `ngteams-server` into `target/lab` too, starts one on loopback unless it runs (SQLite, stored files and a CA
of its own under `<state>/ngteams-lab/.srv-server/`), creates the srv users with passwords kept `0600` there, and
signs the alias in before its window opens (`ngteams sign-in --lab <alias>`, the password on standard input, its
tokens in the alias's `ngteams-lab` items as the broker keeps them), so no password is typed. `NGTEAMS_LAB_SERVER`
(an https origin) with `NGTEAMS_LAB_SERVER_CONFIG` (a node's config, for `user add`) and optionally
`NGTEAMS_LAB_SERVER_CA` use a server that already runs instead, such as a deployment of several nodes. `--stop` of the
last running srv alias stops the server the runner started; its data stays. No Microsoft tenant is reached, so the
lab-contact check for a srv run is local: the srv users on that server.

```sh
scripts/run-lab.sh srv-a
scripts/run-lab.sh srv-b
scripts/run-lab.sh srv-a --shot chats
scripts/run-lab.sh srv-a --stop
scripts/run-lab.sh srv-b --stop    # the last srv alias: the server stops too
```

`--camera <width>x<height>@<fps>[/mjpeg]` gives the sandbox's camera another size and rate, or the still colour
chart as MJPEG, as a USB 2 camera sends 720p (it also turns `--pipewire` on). `--host-egl` renders the sandbox's
compositors on the EGL that the host prefers, not on Mesa's. Beside an NVIDIA GPU, Mesa renders on the CPU. `niri`
then reads each frame of the app from the memory of the GPU, and uses more than four cores in a video call. `NGTEAMS_LAB_SERVER_TURN` (a
coturn's `host:port`) with `NGTEAMS_LAB_SERVER_TURN_SECRET` gives the runner's own server that relay, for calls.
`NGTEAMS_LAB_SERVER_PORT` gives that server its loopback port when its state has none yet. `NGTEAMS_LAB_RELEASE=1` builds
and runs the optimized build in `target/lab/release`; set it the same for each command of a run.
`--build-only --server` also builds `ngteams-server` and `ngteamsctl`.

### The camera CPU bench (`scripts/bench-camera-call.sh`)

The bench measures the CPU cost of the own camera with background blur in a group video call of 9, on this host.
Use it before and after a change to the camera path, on the same host:

```sh
scripts/bench-camera-call.sh                          # 9 clients, 60 s warm-up, 30 s window
scripts/bench-camera-call.sh --clients 5 --keep       # fewer clients; keep the logs and the call's screenshot
```

The run reaches only an own server on loopback and its synthetic `srv-cam1` … `srv-cam9` users, so the lab-contact
check is local. The script builds the optimized lab build first. On a loaded host, a fresh release build can
pass the 30-minute build limit of `scripts/run-lab.sh`: then run the script again, because cargo keeps the crates
that it built. Then it starts coturn in podman and the clients
through `scripts/run-lab.sh`, in temporary XDG homes. `srv-cam1` is the measured client: a 1280x720 MJPEG camera at
30 frames a second and `video_effect = "blur"`. The others have the sandbox's default camera (I420, 640x360, 15
frames a second). Each sandbox gets `--host-egl`, because the compositors must not take the CPUs of the measured
client. `srv-cam1` makes a group chat of all and calls it, the others answer together, and each camera goes on.
After the warm-up, the script samples `/proc/<pid>/task/*/stat` of `srv-cam1`'s app over the window. At the end, or on
a failure or the `--timeout`, it stops each client, the server and coturn. A client starts only while `MemAvailable`
stays above `--min-free-mib` (1500 by default), so a host with little memory gets a smaller call. The table says how
many clients were in the call.

The clients' tokens stay in the `ngteams-lab` keyring, keyed on the server's origin `https://127.0.0.1:47731` and
the `srv-camN` user. The server always takes port 47731, so each run replaces the items of the last run. If port 47731
is in use, the server takes another port, and the script says that this run's items stay.

How to read the table:

- One row is a group of threads with the same name, digits read as `N` (`DSU-N-N` holds each cubecl channel thread).
  `CPU %` is the sum of the group over the window, and 100% is one core.
- `teams-media-cam` is the camera thread: the MJPEG decode, `to_i420`, the edge refinement and the blur. `teams-media-seg`
  runs the person segmentation model: all of it on the CPU, or on a GPU the dispatch, with the GPU work in the
  `DSU-N-N`/`DSD-N-N` threads. `ngteams` is the main (UI) thread. libwebrtc's encoder and decoder threads have
  their own names.
- `(ended in the window)` holds the threads that ended before the window's end.
- `whole process` is the process's own count, the ended threads too. `host` gives how busy the host was in the window and its load. The
  `segmentation` line says if the person segmentation ran on the GPU (and which) or on the CPU.
- All clients and the server share the host's CPUs. Thus compare a number only with a run on the same host, with a
  similar host load. The MJPEG camera sends the sandbox's still colour chart (`pipewire::chart`), without a person.

### Personal accounts

The user installs and runs their own app:

```sh
scripts/install.sh             # only on the user's explicit request
ngteams                                 # ask for the work account, then sign in
ngteams --account you@example.com        # sign in this account, adding it if new
ngteams --forget you@example.com         # remove credentials/config/region; quit its engine first; store stays
```

Several accounts run in one window, switched by the rail's avatars. The personal app uses
`~/.config/ngteams/accounts.toml`, data under `~/.local/share/ngteams/` and Secret Service namespace `ngteams`.
It does not read `lab.toml`. Its normal calls use desktop PipeWire and the camera portal. Agents may read personal
data/config directories, but may run this account themselves only through the read-only runner below; no personal
sign-in, sending-mode testing or access to its keyring items/tokens. See [the full rules](personal-build.md).

### The read-only mode (`scripts/run-personal-read-only.sh`)

```sh
scripts/run-personal-read-only.sh you@example.com
scripts/run-personal-read-only.sh --shot chats
scripts/run-personal-read-only.sh --key ctrl+k
scripts/run-personal-read-only.sh --click 300 200
scripts/run-personal-read-only.sh --windows
scripts/run-personal-read-only.sh --status
scripts/run-personal-read-only.sh --stop       # --keep retains the run instead of deleting it
```

It runs the installed app over a consistent snapshot in `~/.local/state/ngteams-read-only/run/snapshot/`, in its own
UI sandbox. The outside broker serves `get` only; refresh rotations live in memory. No personal source file or
stored token is changed. Transports refuse writes, registrations and call replies below the views, recording
`refused_read_only` with method, host and path shape in `snapshot/data/logs/` (also see `app.log`). It opens no push
channel, calls, PipeWire or camera, catches up by reads every minute and never opens sign-in. The UI offers no
writes, add/remove account or tray item. It does not disturb the user's running instance. The script builds only
`ui-sandbox-run`; it requires an installed binary with read-only support (`TEAMS_BIN` can select its path).

### `ngteamsctl`

`ngteamsctl` drives the running app over its control socket: reads, the window and its views, writes, own status,
calls, the calendar, and a stream of what happens. Nothing in the app has to be turned on, and it asks no
confirmation: the socket is `0600` in a `0700` directory, so only the user's own processes reach it. The server is
one more caller of what the window calls (`Core`, the outbox, the call buttons' path, the status menu's), so it
builds no request of its own. `scripts/install.sh` installs it beside `ngteams` with bash, fish and zsh
completions; `ngteamsctl completions <shell>` prints one.

Each app serves one socket, and `ngteamsctl` picks it by mode. `--socket <path>`, else `$NGTEAMS_CTL_SOCKET`,
overrides any of them:

| app | socket | `ngteamsctl` |
|---|---|---|
| installed `ngteams` | `$XDG_RUNTIME_DIR/ngteams/ctl.sock`, or the app's `--ctl-socket <path>` | (default) |
| lab alias | `$XDG_STATE_HOME/ngteams-lab/<alias>/ctl.sock`, handed in by `scripts/run-lab.sh` | `--lab <alias>` |
| read-only | `$XDG_STATE_HOME/ngteams-read-only/run/ctl.sock`, handed in by `scripts/run-personal-read-only.sh` | `--read-only` |

`XDG_STATE_HOME` defaults to `~/.local/state`. The sandbox clears a lab or read-only app's environment, so it
serves only where its runner's `--ctl-socket` says. On bind, a socket file left by an app that didn't quit is
replaced and one with a live app behind it is refused. The read-only app refuses every write, `status set` and
joins with `refused_read_only`. A lab alias's writes and calls are live lab runs, under the lab-contact check.

```sh
ngteamsctl status                           # version, accounts and their engines, the window, the call up
ngteamsctl accounts                         # each account; an own server's names its server
ngteamsctl chats [--unread] [--limit N]
ngteamsctl messages <chat|channel> [--limit N] [--before <message-id>] [--since T] [--until T]   # with each message's attachments
ngteamsctl teams                            # the teams and their channels with their ids
ngteamsctl thread <channel> <post-id> [--limit N] [--before <message-id>]   # a post and its replies
ngteamsctl download <chat> <message-id> [--name <file> | --index N | --all] [--out <dir>] [--force]
ngteamsctl shared <chat|channel> [--kind all|files|links] [--search <words>] [--limit N] [--since T] [--until T]   # the Shared tab; alias `files`
ngteamsctl unread                           # the badge's counts, per chat and total
ngteamsctl search <words…> [--kind messages|people|files] [--limit N] [--since T] [--until T]   # store + service
ngteamsctl members <chat>
ngteamsctl people <words…> [--limit N]      # as the search's People tab finds them, with presence where known
ngteamsctl person <mri|upn|email|name>     # the profile card, with presence
ngteamsctl presence <mri|upn|email|name>…  # as the presence badges read it; 20 people at most
ngteamsctl activity [--filter unread|mentions|reactions|missed-calls|replies|voicemail|apps] [--search <words>] [--limit N] [--since T] [--until T]
ngteamsctl activity read <item-id> | --all [--wait]   # mark an item read, or "Mark all as read"
ngteamsctl activity unread <item-id> [--wait]
ngteamsctl calendar [--today | --from YYYY-MM-DD [--to YYYY-MM-DD]]
ngteamsctl calendar show <event-id>         # the event card's details: attendees, answers, join link, series, text
ngteamsctl calendar recap <event-id>        # the Recap tab: parts (recording, transcript, AI summary), saved captions, files
ngteamsctl calendar transcript <event-id> [--part N]   # timed lines with the speaker
ngteamsctl recap <chat>                     # the same, by the meeting's chat (a 1:1 or group chat: its calls)
ngteamsctl transcript <chat> [--part N]

ngteamsctl window show|hide|toggle|focus    # hide needs a tray item (no_tray)
ngteamsctl activate
ngteamsctl open-link '<url>'                # a meeting, chat, channel or message link, as `ngteams <url>` opens it; exits 1 if it can't open a Teams link; another link only shows the window (exit 0, noted on stderr)
ngteamsctl open chat <chat> | channel <channel> | calendar | activity | settings [page] | search <words…>
ngteamsctl account switch <account>
ngteamsctl ui state
ngteamsctl action list
ngteamsctl action ShowCalendar              # any registered teams_ui:: action, full or unique short name

ngteamsctl send <chat|channel> '<text>' [--reply-to <post-id>] [--wait]   # '-' reads stdin; each line a paragraph
ngteamsctl send '<channel>;messageid=<post-id>' '<text>' [--wait]          # a reply in the post's thread
ngteamsctl send <chat> '**hi** @Bea Lab' --markdown --mention <mri|upn>[=<name>]  # markdown; a mention at @<name>
ngteamsctl send <group-chat> 'look @Everyone' --mention everyone           # everyone in a group chat
ngteamsctl edit <chat> <message-id> '<text>' [--markdown] [--mention …] [--wait]
ngteamsctl delete <chat> <message-id> [--wait]
ngteamsctl react|unreact <chat> <message-id> like|heart|laugh|surprised|sad|angry [--wait]
ngteamsctl read <chat> [--wait]             # mark read up to the newest message
ngteamsctl new-chat <mri|upn>… [--topic <name>] [--wait]   # a 1:1 chat for one person, a group chat for more
ngteamsctl rename <chat> '<name>' [--wait]  # name a group chat; '' takes the name off
ngteamsctl add-people <chat> <mri|upn|email|name>… [--history none|all|DAYS] [--wait]
ngteamsctl mark-unread <chat> [--from <message-id>] [--wait]
ngteamsctl resend <row> [--wait]
ngteamsctl status get
ngteamsctl status set available|busy|dnd|away|reset
ngteamsctl sync
ngteamsctl calendar respond <event-id> accept|tentative|decline [--note <text> | --no-send] [--series]
ngteamsctl calendar create --start YYYY-MM-DDTHH:MM [--end YYYY-MM-DDTHH:MM | --duration MIN] [--title <text>]
    [--attendee <address>,…] [--optional <address>,…] [--location <text>] [--body <text>] [--teams-meeting]
    [--repeat weekdays|daily|weekly|monthly|yearly [--until YYYY-MM-DD]]
ngteamsctl calendar create --all-day --start YYYY-MM-DD [--end YYYY-MM-DD] …   # the last day included
ngteamsctl calendar cancel <event-id> [--note <text>] [--series]
ngteamsctl calendar reminder <event-id> on|off|toggle [--series]
ngteamsctl calendar meeting-started <event-id> on|off|toggle

ngteamsctl calls
ngteamsctl call <chat>
ngteamsctl answer | decline | hangup
ngteamsctl join <chat>
ngteamsctl join meeting <event-id> [--now]
ngteamsctl mute on|off|toggle
ngteamsctl camera on|off|toggle
ngteamsctl camera-stats                     # the camera loop's timings per stage and its threads' CPU, the newest 10 s

ngteamsctl events [--follow] [--kind K,…] [--chat C] [--from WHO] [--mentions] [--detail] [--lead MIN,…]
ngteamsctl events kinds
ngteamsctl wait <kind> [--match REGEX] [--timeout SECONDS] [--chat C] [--from WHO] [--mentions]
```

- **Addressing**: `--account <upn|mri|index>` (index as `accounts` numbers them, from 0; an own server's account is
  `<server>/<UPN>`, or its bare UPN while no other account has it); by default the account the
  window shows, and for call commands the account ringing or in the call. A chat is its id or its title as the chat
  list shows it (the topic, otherwise the other members' names), in any case; a title several chats share is
  `ambiguous_chat`, listing their ids. A channel is its id, `<team> > <channel>` (as `teams` titles it),
  `<team>/<channel>` or its name; a channel's name where only a chat is taken answers `unknown_chat` that points to
  `teams`. `send` takes a channel too. A settings page is its key or title.
- **Channels**: `teams` lists the teams and their channels as the Teams list shows them (in JSON, `teams` with
  `channels`: `id`, `name`, `title`, `general`, `channel_type`, `hidden`, `archived`). `messages` on a channel first
  syncs it as the channel view does when it opens (`synced`: false when the sync failed or took more than 30 s, and
  the rows are the store's). A reply's row names its post (`post`), and a post's row counts its stored replies
  (`replies`); a post carries its `subject` and, when it came by email, `email` (`from`, `sender`, `to`, `cc`,
  `recipients`). `thread` reads one post and its replies; a reply's id names its post's thread.
- **History**: when the store holds too few messages, `messages` loads older pages from the service, as the chat
  view does on a scroll back, for up to 60 s and 20 pages. The answer tells why it stopped. `cut` is `limit` or
  `line` (the 8 MiB line was full): older messages remain, and `--before <last id>` gives them. Else `end` is
  `beginning` (the first message of the chat, channel or thread: the service said that nothing is older), `since`
  (the next message is older than `--since`) or `store` (the load failed, took too long or read its 20 pages, or
  the chat was never synced, and the service can hold more). `thread` reads only the store.
- **Time window**: `--since` and `--until` on `messages`, `search`, `activity` and `shared` take an RFC 3339 time
  (`2026-11-20T09:00:00Z`) or a local date (`2026-11-20`). `--since` keeps what arrived at that time or later,
  `--until` what arrived before it (a date includes that day). `messages --since` loads older history until it
  reaches that time. In JSON, `since` and `until` are ms since the epoch.
- **Writes** go through the outbox as the window's do. Each answers with its outbox row as its first attempt left it;
  `--wait` waits up to a minute more for it to settle (`sent`, `failed`, or `unknown`: it may have arrived, and only
  `resend` sends it again). A write the app didn't answer in time may still go out: check
  `events --follow --kind outbox` or `messages <chat>` before writing it again. `send` and `edit` take plain text,
  each line a paragraph. With `--markdown` (in JSON, `markdown`), the text is markdown: bold, italic,
  strikethrough, inline code, blocks of code, lists, quotes, headings (level 3 at most) and links. The app sends the
  same HTML that its compose box sends for those formats. A line break stays a line break, and HTML in the markdown
  stays text. Each `--mention <who>[=<name>]` (in JSON, `mentions: [{"who","name"}]`) makes each `@<name>` outside
  code and links a mention, as the box's picker does. `<who>` is an MRI or UPN of another chat member (in a standard
  channel or its threads, a person of the team), or `everyone` in a group chat. Without `=<name>`, the name is the
  member's name in the app (`Everyone` for everyone); a name that the app still looks up gets 3 seconds at most.
  Marks around a mention (`**@Bea**`) are not kept: the mention goes out without them.
  A `=<name>` that the text does not hold, or an empty `=<name>`, is a usage error on the command line. An
  `@<name>` that is only in code or a link, or that more letters or digits follow (`@Beatrice` for `Bea`), is
  `bad_request`. So is a `<who>` without `=<name>` whose name the text does not hold, an empty name in JSON or of a
  member whose stored name is empty, and a `<who>` that is not another member (a bot too, which the box can also
  offer).
  The app never sends such a text without the mention. `send` to a channel makes a new post. With `--reply-to <post>` (in JSON, `reply_to`), or to
  `<channel>;messageid=<post>`, it replies in the post's thread, as "Reply in thread" does. A reply's id names its
  post's thread. The post must be in the store (`messages` or `thread` on the channel syncs it), else `bad_request`;
  a chat with a post is `bad_request` too. `new-chat --topic` names a new group chat as "Add group name" does; a name with fewer than two people is `bad_request`.
  `status set` chooses as the status menu does, kept in the settings; `reset` hands the
  status back to the app.
- **Chat admin**: `rename` names a group chat as "Name group chat" does, and `add-people` adds people as "Add
  people" does. Each person is named as `person` names them, but only by MRI, address or whole name: a part of a name is
  `ambiguous_person`, with the people it can be. `--history` gives them none of the history (the
  default), all of it, or that of the past days. A 1:1 chat, a meeting's chat or a channel is `not_a_group_chat`,
  and a person in the chat already is `bad_request`. `mark-unread` marks a chat unread as the chat list's "Mark as
  unread" does, or from a message on with `--from`. Without `--from`, a chat that is unread already answers `done`; a channel is
  `bad_request`. `read` ends the mark, as "Mark as read" does. `activity read` and `activity unread` mark an item
  by the id that `activity` lists, and `activity read --all` is "Mark all as read". An id that the feed does not
  have is `unknown_activity`.
- **Cards**: `messages`, `search` and the `message` event give a card's text, not Teams' "Sent a card": one line
  for each text, fact (`title: value`) or button (a link's button as `title (link)`), in the order of the card,
  containers and columns too. This includes Adaptive, hero, thumbnail and Office 365 connector (`MessageCard`) cards,
  and the app cards of a link after the message's text. Dates are in UTC. A card with no text says "Sent a card". In
  `messages` and `search` mark each card message (also one whose cards cannot be read) and each message with a link's
  app cards: in the table such a row starts with `(card)`; in JSON it has `"card": true`. The `message` and
  `message_edited` events have the same mark. `search` finds a card by its text.
- **Search**: `search` gives what the app's search gives. By default it gives the messages that the store finds in
  the listed chats and the messages of the service's Messages tab, which also finds channel messages and messages
  older than the store. A message that both found is one row. The rows come the newest first. Each row has its
  `source` (`store`, or `service` when only the service found it) and its `place`: the chat's title, or
  `<team> > <channel>`. A service row that the store does not hold has the snippet around the match as its text.
  `--kind people` and `--kind files` give the service's People and Files tabs. `--since` and `--until` keep the
  files changed in the window, and refuse people. The app waits up to 30 s for the service. If the service fails or
  answers later, the answer gives the store's rows and `service` (`failed` or `timeout`), and the table ends with a
  note. That alone is never an error.
- **People**: `people` asks the service's people search, as the search's People tab does. `person` and `presence`
  name a person by MRI, or by UPN, email or display name as that search finds them. A part of a name matches each
  person the search finds for it. An address matches only a person for whom the search gives that address, the UPN
  or a mail address (a guest's or an alias's mail). Nobody is `unknown_person`. Several people are `ambiguous_person`, with each one's
  MRI and name. `person` shows what the profile card reads, filled from the search where the card has nothing.
  `presence` asks the engine as a badge does, so the engine watches those people from then on. The views share that
  watch of 20 people: each new person asked about drops the badge asked about longest ago, which shows unknown until
  its view asks again. It waits up to 20 s
  for someone the app did not know yet, then says `unknown`. The app reads no status message, so none is shown.
- **Rows**: each `messages` row tells what the chat view shows with the message. In the table, a bot's or an app's
  name is followed by `(bot)`, or by `(app)` where the app shows Teams' "App" mark (an outgoing webhook's reply). A
  system line (a call that started, ended or was missed, people added, left or removed, a new chat name) has the text
  that the chat view draws and starts with `(system)`. A tenant policy's notice starts the row as
  `(policy: <notice>)`. After the text and the attachments come the links' previews, each `<<title> <url>>`, then the
  reactions, `{<kind>x<count> …}`, with `*` on the account's own. In JSON the row has `bot`, `app`, `system`,
  `policy`, `links` (`url`, `title`, `description`) and `reactions` (`reaction`, `count`, `mine`), each only when
  there is one. The table of `chats` ends with each chat's preview line; the table of `calendar` shows the organizer
  and the location.
- **Text**: `messages`, `thread`, `search` and the `message` event give the text with the structure that the chat
  view draws, read from the same sanitized rich text. A quote is a block of `> ` lines, under `> <name> wrote:` when
  it names its sender (a plain quote has only its `> ` lines); a forwarded message's block is under
  `> Forwarded from <name>:` (a forward inside it is under `> Forwarded:`). A link whose text is not its URL is
  `<text> (<url>)`, and a mention is `@<name>`. A list item starts with `- ` or `<n>. ` (a nested list is indented),
  a table row is `| <cell> | <cell> |` (a header row has a `| --- |` row after it), and a block of code is in a
  ```` ``` ```` fence with its language. A message longer than the 64 KiB that the app reads, or whose text
  grows past 256 KiB (deep nested lists or quotes indent each line again), or whose quotes', links' and mentions'
  rows together grow past 256 KiB (a row that does not fit is cut, and a link or a mention that does not fit is left
  out), has the line
  `[cut: the app gives only the first part of this message]` after its text (and before the text of its cards). The
  sender's own words can hold these marks too: the JSON fields are the structure. In JSON, each of these has optional fields: `quotes`
  (`message`, `sender`, `sender_name`, and `text`, the quote's own text without the quotes in it; a quote in another quote comes before it), `hyperlinks` (`text`, `url`), `mentions` (`name`, `mri`, `kind`; only the message's own: a mention in a reply's quote or a forward is the
  original's),
  `forwarded` (`sender`, `sender_name`, `at`, `chat`, `message`) and `truncated`. In the `message` event, a forward
  names its original sender by MRI.
- **Downloads**: `messages` lists the attachments of each message after its text, `[<index>: <name>, <type>]`
  (in JSON, `attachments` with `index`, `name`, `kind` `file` or `picture`, and `file_type`; files first, then the
  pictures in the text). `download` saves them in `--out` (the current folder without it; made when it is not there). The app
  reads them as the chat view does: a SharePoint or OneDrive file through Graph, an own server's file on its server,
  a picture in the text as the chat shows it. `ngteamsctl` gets no token. Without `--name`, `--index` or `--all`,
  the message's only attachment is saved. A picture is saved as `image-<index>` with the extension of its format. A
  name never leaves the folder, and a file that is there already (or its `<name>.part`) is replaced only with
  `--force` (else `file_exists`). A download not done in an hour answers `timeout` and goes on in the app. The read-only app downloads too: a download is a read.
- **Shared**: `shared` (also `files`) lists what the chat's Shared tab lists: the files and links of the chat's
  stored messages, the newest first, from the same reads. A channel's are the store's, and `messages <channel>`
  syncs it. `--kind` keeps the files or the links, as the tab's pills do, and `--search` keeps what its keyword box
  finds. `--since` and `--until` keep a time window, and `--limit` the newest (50 by default, 1000 at most). Each row
  gives the time, who shared it (the engine's name, else the message's), the type (a file's type, or `link`), the
  name, the message id, a file's index and the link. `download <chat> <message> --index N` saves that file. In JSON,
  `shared` has `chat`, `title`, `items` (`kind` `file` or `link`, `name`, `url`, `file_type`, `time`, `sender`,
  `sender_name`, `message`, `index`) and `cut` (`limit` or `line`) when more items remain. A cut page ends on a whole
  time, so it can hold fewer rows than `--limit`; its `until` (ms), when given, is the `--until` of the next page,
  given as an RFC 3339 time with its milliseconds (the text form prints it so).
  Without it, every row has the time of the next item, and only a larger `--limit` gives the rest. No message gives a
  file's size, so a row has none. A chat that shared nothing gives no items, not an error.
- **Calendar**: `calendar` rows give the time, the flags, the location and the organizer. `calendar show` reads
  the event whole and adds what the event card shows: the organizer's address, the answer of the account, the
  attendees (optional ones marked), the join link, the series id, how the series repeats (the summary of the
  scheduling form; for an occurrence, from its series) and the text as plain text. Only the organizer's copy tells
  the answer of each attendee, so the other copies give no attendee answers. In JSON, these are the optional fields
  `organizer_address`, `response`, `attendees` (`name`, `address`, `optional`, `response`), `join_url`, `series`,
  `recurrence` and `body`. An answer is `organizer`, `accepted`, `tentative`, `declined` or `not_responded`. An
  event id that the calendar doesn't have gives `unknown_event` (`calendar show`, `join meeting`, `calendar respond`,
  `calendar cancel`, `calendar recap` and `calendar transcript`).
- **Recaps**: `calendar recap` and `recap` read what the meeting chat's Recap tab shows, through the same `Core`
  reads: Teams' recordings and transcripts as parts, the live captions of its calls saved on this computer as parts
  of their own (Teams' transcript of the same time wins), and the files shared in the chat. The part numbers are
  the ctl's own: all of the chat's parts by their start, also the transcripts that the tab hides. The tab numbers
  the parts within the session of one call, so its "Part 2" can be a different number here. A part gives its
  `start`, `end`, the `recording`'s sharing link, the item's `link` and `transcript`: `teams`, `saved`,
  `unavailable` (Teams lists one but gives no address, as for a 1:1 or group call) or `none`. A part whose AI
  summary was made on this computer gives it as `summary` (`purpose`, `takeaways`, `topics` with `title` and
  `points`, `next_steps` with `owner` and `text`, `questions`, `made_with`, `made_at`); the recap reads only the
  kept summary and never starts the AI tool. `saving` says that a recording is still being saved.
  `calendar transcript` and `transcript` give each part's transcript (or `--part N`'s) as lines: `at` and `end` (ms
  into the part), `speaker` and `text`, one for each paragraph of a speaker's turn. When a part's transcript cannot
  be read, that part has `unread` and no lines, and the other parts are given; with `--part N` it is `engine`. A
  transcript that is too large for one line of the socket keeps the parts and lines that fit and has `cut`; read one
  part with `--part N`. A recap that is too large for one line is `engine`. A meeting that left nothing gives no parts, not an error. An event with no Teams meeting is
  `no_meeting`, and a part that the recap does not have is `bad_request`. When Teams' recap cannot be read, the
  answer is `engine`; but if captions are saved, they are the parts, and the recap and the transcript have
  `teams_unread`. The read-only app reads recaps too.
- **Calendar writes** go through the outbox as the calendar's own writes do: one attempt, and nothing is sent again
  after an unknown outcome. Each answers `event_written` with `action` (`accepted`, `tentative`, `declined`,
  `created`, `cancelled`, `deleted`, or a switch's, below) and the event's `id`. `calendar respond` answers an invitation as the event
  card's buttons do: `--series` answers the whole series, `--no-send` does not tell the organizer, as "Email
  organizer" unticked. It answers only someone else's invitation that asks for an answer and is not cancelled.
  `calendar create` saves the fields of the New event form, with the form's defaults for the rest (busy, a reminder
  15 minutes before, not private, no category). Times are local, and an event lasts 30 minutes without `--end` or
  `--duration`. The answer gives the new event's row (`event`). `calendar cancel` cancels a meeting that the account
  organizes, with `--note` to its attendees; an own event with no attendees, or one cancelled already, is deleted,
  as its card's Delete does, and a meeting that another organizer cancelled is deleted, as "Remove from calendar"
  does. With `--series`, the series' master is read and removed by its own state: an occurrence of a series that
  still stands does not delete the series, even when that occurrence is cancelled. Another organizer's meeting and
  a channel's meeting that still stand give `not_offered`. An outcome
  that is not known gives `outcome_unknown`: the write may have been saved, so look at `calendar` or `calendar show`
  before you write it again. The app answers within 3 minutes.
  `calendar reminder` and `calendar meeting-started` set the Reminder and Meeting started switches of a Teams
  meeting's card (`action` `reminder_on`, `reminder_off`, `meeting_started_on` or `meeting_started_off`). The
  reminder goes on 15 minutes before or off, for the occurrence or, with `--series`, the whole series; nobody else
  is told. Meeting started off mutes the meeting's chat, as Teams does, so a series changes as a whole. Another event
  gives `not_offered`.
- **Calls** are asked as the call buttons ask them (the one-call rule, the call window and devices apply) and answer
  with the call's row once the engine took it. `mute` and `camera` with `on`/`off` change only what differs.
  `join meeting` opens the pre-join as the calendar's Join does; `--now` joins at once (microphone on, camera off).
- **Camera timings**: while the camera is on in a call, the camera thread closes a window each 10 s. `camera-stats`
  shows the newest window: the frames, the `dropped` frames (they did not convert), the `adapted` frames (libwebrtc's
  source did not take them: usually its adapter held them back to keep the target frame rate, which falls when CPU or
  bandwidth is low; also when no sink wants them yet, before the answer gives the call a send stream), and the count, mean, p95 and maximum
  of each stage of a frame. The stages are `decode` (MJPEG), `to_i420`, `segment` (the hand-off to the segmentation: a copy of the frame and a swap of the mask buffers), `model` (on
  the model thread: the frame scaled for the model, one run of it and the smoothed 8-bit mask), `refine` (the edge), `compose`, `self_view` and `send` (the hand-off to libwebrtc). A stage does
  not include the stages inside it. On Linux it also shows the CPU time of the `camera`, `segmentation` and `gpu`
  (`DSU-*` and `DSD-*`) threads, as a share of one core. The app's `debug` log has the same window as one line,
  `camera timings over …`. The window stays after the camera or the call stops, and `camera-stats` shows its age;
  no window is there before the first camera in the app ran for 10 s.
- **Output** is tables and one line per event; `--json` prints each response, error or event as the JSON line the
  app sent. The wire is a JSON line per request (`{"id":N,"cmd":"…","account":"…"}`), answered
  `{"id":N,"ok":{"kind":"…",…}}` or `{"id":N,"error":{"code":"…","message":"…"}}`, after a `hello` that checks the
  protocol version; the types are in `crates/teams-ctl/src/protocol.rs`. Error codes: `unknown_account`,
  `unknown_chat`, `ambiguous_chat`, `busy`, `no_calling`, `no_call`, `not_ringing`, `no_video`, `no_meeting`,
  `unknown_event`, `not_offered`, `outcome_unknown`, `no_tray`, `no_window`, `unknown_action`, `refused_read_only`,
  `stopped`, `timeout`, `bad_request`, `version_mismatch`, `engine`, `no_attachment`, `file_exists`,
  `unknown_person`, `ambiguous_person`, `not_a_group_chat`, `unknown_activity`. The protocol is version 8 (version 7
  had no `camera_stats`, version 6 no `markdown` and no `mentions` on `send` and `edit`, version 5 no `shared`,
  version 4 no `recap` and `transcript`, version 3 no `topic` on `new_chat`, version 2 no `reply_to` on `send`,
  version 1 no attachments and no `download`).
- **Exit codes**: 0 success; 1 an error answer, a write whose row failed (with `--wait`, one not sent), or a stream
  that ended early or lagged; 2 no app on the socket, no socket path, or a usage error; 3 `wait` timed out.

**Events.** `events --follow` prints every event the filters let through until the app closes the stream; without
`--follow` it prints the first one. `wait <kind>` prints the first event of that kind whose JSON line matches
`--match` and exits 0, or 3 past `--timeout` (which the connect counts towards; without it, it waits on). `--kind`
and `wait` take `message*`-style prefixes. A subscriber that falls behind gets a last `lagged` line and the stream
ends. Each line is `{"event":"<kind>","account":"<upn>","at":<ms>,…}` and carries only what its source holds:

| group | kinds |
|---|---|
| messages | `message` (chat, message, sender, text with its structure (see **Text**), `from_me`, `mentions_me`, `source`: push, catch_up or replay; new messages only, never older history; and the row's fields, see below), `message_edited` (the same, without `source`, when the store holds the message), `message_deleted`, `reaction` (with `--detail`, the message's current reactions), `typing`, `read` (the account's read horizon moved) |
| chats | `chat_changed`, `teams_changed`, `unread` (a chat's count and the account's total, as the badge counts) |
| people | `presence` (MRI, availability), `own_status` (the account's reported status, whoever changed it) |
| outbox | `outbox` (row id, write, chat, state: queued, sent, failed, unknown) |
| calls | `incoming_call`, `ring_ended`, `call` (state, and the reason once ended), `call_participants` (joined, left), `lobby`, `voicemail`, `call_window` (open or closed) |
| calendar | `meeting_starting` (event id, subject, start, minutes to it, whether it is joinable), at each `--lead` (default 5 and 0 minutes) |
| app | `connection` (connected, disconnected, stopped), `caught_up`, `catch_up_failed`, `engine_failed`, `signed_out`, `account_added`, `account_removed`, `notification` (a desktop notification shown: title, chat), `ui` (the shown account, view, chat or window changed) |

A `message` event and a `message_edited` event also carry what a `messages` row tells besides the text, each field
only when there is one: `chat_title` (as `chats` gives it, a channel's `<team> > <channel>`; a bot's 1:1 chat by the name its messages gave, not by its app), `card`, `system`, `bot`,
`attachments` (as `messages` gives them, so `download <chat> <message> --index <n>` saves them), `post` (a channel
reply's post: `thread <channel> <post>` reads it), `subject`, `email`, `policy` and `links`. A reply's quote is in
`quotes`. A line names the chat by its id, then its title in parentheses, and gives the text with the marks of a
`messages` row: `(reply to <post>)`, `(card)`, the attachments and the links. The app reads these fields from the
store when the event comes, and sends the events in the order they came. The events read no name and no app from the service: the
sender's name is the one that the message carried, and a forward names its original sender by MRI.
`message_deleted` carries only the chat and the message.

**Hand-off.** A second `ngteams` on the personal build, with no flags or with one Teams link, doesn't start a second
app: before taking any lock it asks the app on its socket (`--ctl-socket` when given, else the personal one) to
`activate`, or to open the link, and exits 0. A meeting join link (`msteams:/l/meetup-join/…` or
`https://teams.microsoft.com/l/meetup-join/…`) opens that meeting's pre-join. A chat's, a channel's or a message's
link (what Teams' Copy link gives, on `teams.cloud.microsoft`, `teams.microsoft.com` or `msteams:`,
[chat.md](protocol/chat.md#links-to-a-chat-a-channel-or-a-message)) opens that chat, channel, or message in its chat
or channel thread. The app opens it in the first account of the link's tenant (each account when the link names
none, the one shown first) whose store has the chat or whose teams list the channel. If no account sees it, the window
says so in a dialog (with Teams' words for a chat, the client's own for a channel), and the launch exits 1 with that
message. A chat that no store has yet is looked for again for some seconds while an account's first catch-up hasn't
come. A tenant that no account here has, or whose account is signed out, is said in the same dialog too. Any other link shows the window and says that it was not opened. With nobody behind the socket (no file, or a stale one) the launch starts the app, which
opens a given link once up. An app that takes the connection but doesn't answer in time (a second to connect, five
to answer, a link's up to 95), or answers an error, is said and the launch exits 1 without starting another app;
one still starting (holding its accounts before it serves) is asked again for 15 seconds. `--forget`, `--account`,
the lab and the read-only mode never hand off. The installed desktop entry runs `ngteams %u` and handles
`x-scheme-handler/msteams`, so a meeting link clicked in the browser comes here.

### UI and diagnostics

The Activity pane opens with Ctrl+1. Shift+Esc marks all activity as read; Ctrl+Alt+U toggles Unread and
Ctrl+Alt+M toggles @Mentions.

The three-pane window provides chats, teams/channels, a rich-text compose box, search and calendar. Ctrl+K opens
the chat/command switcher, Ctrl+E searches, Ctrl+F finds in the open chat or channel, Ctrl+2 focuses the chat list,
and Ctrl+4 opens Calendar. Message-list keys include `r` reply, `a` react, `e` edit own message, Delete own message,
Ctrl+C copy and Escape clear selection.
The compose editor supports formatting, emoji, mentions and quotes; Enter sends, Shift+Enter inserts a line break,
and expanded formatting mode uses Ctrl+Enter to send. A meeting chat's header has Teams' Chat, Shared and Recap tabs:
Recap plays the meeting's recordings with their transcripts (search, download), as a recording's "View recap" opens
it, and its More options downloads a recording the account may download
([docs/protocol/recap.md](protocol/recap.md)). Its AI summary is made on this computer when asked for, laid out
as Fathom's call summaries (purpose, key takeaways, topics, next steps with owners, open questions; a click on a
point plays the recording from there), by Claude Code or the Codex CLI with any model it takes (by default Claude Sonnet or GPT-6.1-Terra;
Settings → Calls → Meeting recaps, the same tool-and-model control as the captions'): the transcript then goes to that
tool and its provider. Each AI setting can also pick an AI provider that the app asks with an API key: the Anthropic
API, the OpenAI API, or an OpenAI-compatible server at its own base URL (`crates/teams-ui/src/local_ai/providers.rs`,
`api.rs`; the requests are `teams-core`'s `ai_api`, as `teams-ui` holds no HTTP client; Settings → General → AI
providers). Automatic is the first provider in the user's order that can work. A
Claude Code or Codex CLI found on the `PATH` joins the list by itself. The keys stay in the system keyring; the
settings file keeps only `key = "keyring"`. The summary is kept per recording, copied as Markdown, or sent to the
meeting's chat after a preview. Settings control appearance, notifications, privacy,
calls/devices and diagnostics. Native sandbox tests in `crates/ngteams/tests/{window,accounts_window,call_window,ui_tour}.rs`
exercise these views against the mock.
The focused Linux calendar layout check is `GPUI_SMOKE_REQUIRE=1 cargo test -p teams-ui --test calendar_window`;
it saves synthetic day/work-week shots at 1024px and 1280px in both themes under `target/ui-shots/calendar-*.png`.

Calls open a separate window; closing it leaves the call. Its toolbar follows Teams': Transfer and Hold (1:1 calls;
Resume while held), Chat (the call's chat beside the stage), People, Raise and React (group calls and meetings), View (Gallery or
Speaker, Focus on content while a share shows, Show videos first, Max gallery size; More options: Turn off other
videos, Hide me, Full screen), More, camera, microphone, Share (any call with video: "Share content", the screen or window picked at the
desktop's screen-cast portal; Stop sharing while shared) and Leave (End meeting, after a confirmation, for a meeting's
organizer). A 1:1 call the far end holds shows its avatar over "On hold"; the far end's shared screen (in a group call,
anyone's) takes the stage, the people beside it. The gallery shows equal 16:9 tiles, the account's own among them in a
group call, as many to a page as Max gallery size (4, 9, 16 or 49) and the window allow, the rest on pages turned
with `<` `>`; the strips beside a share and under the speaker page the same way, and nothing on the stage covers the
toolbar. `GPUI_SMOKE_REQUIRE=1 cargo test -p teams-ui --test call_large_window` saves calls of 10 to 50 people on
three screen sizes under `target/ui-shots/call-large-*.png`. People's "Invite someone" adds someone to a chat's call (a 1:1 call becomes a group call in a new
chat of the three); who doesn't answer shows "No response" with Call again. Transfer (1:1 calls) holds the call and
transfers it to someone picked; a call the far end transfers calls the target at once. More's Record and transcribe starts a recording with its transcript after asking the spoken language (video
and audio, or the audio alone), or a transcription on its own; Stop recording and Stop transcription, after asking,
stop anyone's. Show transcript opens the Transcript pane with the transcription's starts and stops (it opens by itself
for its starter); the recording lands in the chat as Teams saves it. More → Settings → Call health shows the call's
network, audio, video and screen sharing measures as its media reads them (nothing goes to Teams). The main window
keeps an in-call strip.
Ctrl+Shift+M mutes, Ctrl+Shift+O toggles camera, Ctrl+Shift+K raises or lowers the hand and Ctrl+Shift+H leaves.
Camera starts off; only the user's action turns it on.
Notifications, tray and device access use the session selected at startup: desktop for the user's normal app,
private sandbox for lab/tests. One call or ring is admitted at a time across the app's accounts.

The diagnostic file is `<data>/logs/teams-app.log` (the retained filename), mode `0600` in a `0700` directory,
rotated at 8 MiB with four older files. `TEAMS_APP_LOG=<error|warn|info|debug>` overrides the settings' level;
`trace` is treated as `debug`. Info stays payload-free. Debug includes every API request/response, including token
auth and authz calls, and both directions of every Trouter frame, with credentials redacted by `teams-log`.
It still holds message text, names and service answers: **never share a debug log or commit it, even sanitized**.
Copy diagnostics includes app/build/log details and recent diagnostic lines; any debug content is labelled unsafe
to paste. There is no separate write-decision log.

#### Translating the message you write

Every message box (a chat's, a channel's post and reply boxes, editing a message, New message) has Translate
(Ctrl+Shift+Y) in "+", with Correct and the "Translation language" row, until the user shows it on the toolbar; a
shown Translate has a chevron beside it that opens the language list. Translate replaces the
draft with its translation, in place and as one edit, so Ctrl+Z brings the draft back; mentions, links that show their
address, inline code, blocks of code, pictures and line breaks never go to the tool and come back as they were, and
formatted words stay formatted. While it runs, a line over the box shows the language and the tool with Cancel (Escape
or its "Stop translating" row or button cancel too); a failure keeps the draft and says why, with Try again, and with no
tool installed it offers the settings. The "Translation language" row opens a searchable list of common languages, and
any other language can be typed. The language is one setting for every box and account in the app, kept across restarts;
it and the tool are in Settings → General → Message translation ("Translate my messages into") (the tool: Automatic, which is Claude Code when
installed and else Codex, or either one; by default Claude Sonnet or GPT-6.1-Terra). The draft's words, the
language and the chat's recent messages with their writers' names (and the quoted message of a reply) go to the tool
and its provider, as for Correct, so that names, terms and tone come out right; the tool translates only the draft.
Tokens never go (`crates/teams-ui/src/draft_translate.rs`).
This language is apart from the one a message's "Translate" shows it in (Settings → General → Chat translation,
"Translate messages into this language"), so a user can read in one language and write in another. A settings file
of an earlier build, with one language, gives it to both.

#### The message box toolbar

The toolbar shows Format, Emoji, Attach files, Loop components, "+" (Actions and apps) and Send. The AI tools,
Correct and Translate, are rows of "+" until the user shows them; then they are buttons after "+". To show or hide a
button, right-click the toolbar or select "Customize toolbar" at the end of "+", and set or remove its check; the
same list is in Settings → Appearance → Message box toolbar. "+" and Send cannot hide. A hidden button's action
stays in "+", with its icon and key: Teams' own actions first, then the AI tools. The choice is one setting for every box, kept across restarts
(`crates/teams-ui/src/compose/menus.rs`).

#### The message hover bar

A message's hover bar shows the quick reactions, "React", Edit, Reply and "More options", as in Teams. To show or
hide a button, right-click the bar or select "Customize" at the end of "More options", and set or remove its check.
The list also offers Copy text, Delete, Mark as unread and Translate, which are in "More options" until the user
shows them. "More options" cannot hide. A hidden button's action is a row of "More options", and its key still acts.
A button that does not apply to a message (Edit on someone else's message) does not show on it. Each account keeps
its own choice across restarts (`crates/teams-ui/src/chat_view/bar_customize.rs`).

## Captures and fixtures

A recorded run writes `captures/<scenario>/<ts>/events.jsonl` under the lab's data dir, never into the repo. Captures
never enter the repo, not even sanitized.

`export` writes a sanitized **reference copy**. It always refuses any destination inside a git work tree (checked with
`..` and symlinks resolved), a destination that is a symlink, and a `..` after a directory not yet created. The copy
never enters the repo, so what export's checks find in it is printed as warnings (kinds, placeholders, event and line
numbers, never a value) and the whole copy is written: a word (3 characters or more) of a name found in the capture
left in the result at any layer of encoding (an ordinary word that is also a name's word counts too; a name never seen
under a name field, or a shorter word, is outside that check), a line too deeply encoded to check, and anything the
fixture guard finds. A word of a name is never replaced inside a host, so the copy keeps every host intact: a public
Microsoft protocol host such as `teams.microsoft.com` is never taken for a name, and a word of a name that is also a
label of any other host is left there and counted in the warnings (it is still replaced everywhere else). Only a real
host counts: a URL's authority (as written or encoded), a `Host`-style header's value, a cookie's `Domain=`; a dotted
name (`Mei.Li`, `jun.hao.li`), a file name (`quill.notes.md`) or prose gets the name replaced, and that is counted in
the warnings too, since such a run may be a host nothing around it gave away. `--strict` turns every one of these
warnings back into a refusal that writes nothing. Teams meeting codes and join passcodes (of letters only too) become
`<meeting:N>` and `<token:N>` wherever they show, a host included, invitations read in every language the web client
has locale strings for, and the fixture guard flags a join link, a meeting id or a passcode left in the clear. The
sanitizer is defence in depth, with known gaps (`docs/backlog/sanitizer-defence-in-depth-known-gaps.md`).

Committed fixtures are written **synthetic-from-capture**: an agent reads the reference copy locally and writes a
fixture of the same shape with made-up values. A call's fixture holds made-up network data: addresses in the
documentation ranges (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`, `2001:db8::/32`), placeholders or values
that say they are made up (`SyntheticUfrag`) for ICE and TURN credentials, and a placeholder or one byte repeated
(`AA:AA:…`) for a DTLS fingerprint; the guard flags anything else. Fixtures live in any `tests/fixtures/` of the workspace: the top-level
one, a crate's, a spike's (`spikes/*/tests/fixtures/`). Every fixture declares itself synthetic: a JSON file has a
top-level `"_synthetic"` note (what it is shaped like, that the values are made up), a JSONL file has one on its first
line (a header line of its own, or on every line), and any other text file starts with a `_synthetic: …` line, bare or
after its own comment opener. Only an empty `.gitkeep` is not a fixture. `cargo test -p fixture-guard` fails on an
unmarked fixture (`committed_fixtures_are_marked_synthetic`) and on anything the guard finds in any `tests/fixtures/`
or `docs/` (`committed_fixtures_and_docs_are_clean`). The only directories exempt from the marker are test inputs that
are not shaped like anything Teams sends, listed in `fixture_guard::synthetic::TEST_INPUTS` (proto-lab's test pages
and mini bundle); the guard still scans them.

## Tests

Choose checks for what the change can break; [AGENTS.md](../AGENTS.md) defines the scope. Typical checks:

```sh
cargo fmt --all --check
cargo check -p <crate> --all-targets
cargo clippy -p <crate> --all-targets -- -D warnings
scripts/lint-report.sh
cargo test -p <crate> [--test <name>] [<filter>]
cargo test -p fixture-guard
python3 -B -m unittest discover -s scripts -p test_run_lab.py
```

The UI tour accepts `NGTEAMS_TOUR_FILTER=<comma-separated-step-names>` for a focused set of screenshots; include
any steps that set up the selected views. `NGTEAMS_TOUR_LANGUAGE=ru` runs the tour's app in that language. The `window` sandbox test accepts `NGTEAMS_STARTUP_DEVICES=blocking` or
`deferred` to time eager versus background native device discovery around the same mock-engine startup and first
window. Each run supplies a fresh empty `GST_REGISTRY` file; append `-slow` to either mode to add a synthetic
three-second discovery delay.

The widest local gates are `cargo clippy --workspace --all-targets -- -D warnings` and
`PROTO_LAB_REQUIRE_CHROME=1 GPUI_SMOKE_REQUIRE=1 cargo test --workspace`. Ordinary tests use synthetic mocks and
throwaway browser profiles. No live tenant write may come from a `cargo test` process; native live tests must use
the normally built lab app through `run-lab.sh` after the agent's check.

### Coverage

Install `cargo-llvm-cov` (`cargo install cargo-llvm-cov --locked`) and the pinned Rust toolchain's LLVM tools
(`rustup component add llvm-tools-preview`). The reporting helper requires Python 3.11 or newer; the wrapper uses
Bash and `flock`. Run a selected crate's tests and local coverage gate with:

```sh
scripts/coverage.sh -p teams-store
scripts/coverage.sh -p teams-store --require-target   # require 90% on every measured metric
scripts/coverage.sh -p teams-log --no-gate            # measure a crate before establishing its baseline
scripts/coverage.sh -p teams-log --test-threads 3     # explicitly change test-harness concurrency
scripts/coverage.sh -p teams-log --profile-mode ordinary  # diagnostic exit-time profiling
scripts/coverage.sh --webrtc-cache /absolute/path/to/linux-x64-release  # reuse a matching SDK
python3 -B -m unittest discover -s scripts -p test_coverage_report.py
```

Coverage runs every selected test with `--test-threads 1` by default. Overlapping harness cases can fork while
another case still holds a generated fake-browser script open for writing, causing `ExecutableFileBusy` when it
starts. Serial execution avoids that overlap in coverage runs; ordinary `cargo test` keeps its configured harness
concurrency. `--test-threads N` accepts a positive integer to change the harness concurrency; concurrency exercised
inside a test stays part of that test.

`coverage.toml` holds the 90% target and measured standalone baseline floors for all runtime crates. Raise floors
as tests improve; never lower them or exclude runnable code to pass. Baselines are measured with each crate
selected alone. Some standalone floors remain below 90%; the full workspace also exercises libraries through their consumers' integration suites and can cover more code.
`--require-target` always enforces 90% for every selected crate, independently of those baseline floors.
The [Coverage CI workflow](ci.md) requires the 90% target on pull requests and `main`, using hosted CPU runners
and software graphics. CI builds once, distributes test targets across `SHARDS` jobs (`.github/ci/targets.py`), then merges LLVM profiles before
applying the unchanged per-crate gates; only the hardware DMA test is excluded there. Running the script without
`-p` selects all crates with runtime code, including the lab and test-support tooling. Generated WPE bindings and
the standalone video spike are excluded. Retained typed-construction compile checks run in `teams-proto` and
production-only mock-origin/registrar checks run in `teams-trouter` as part of the normal test gate.
Third-party code and tests outside `src/` do not enter the totals.

Baseline floors are measured and validated with one `-p <crate>` alone. Combined runs also count hits from dependent
crates' tests, so use them to find gaps; their higher totals cannot establish or validate an individual crate's floor.

On Linux the wrapper uses LLVM continuous profiling with counter relocation and `%p-%m%c.profraw`, verified on the
pinned Rust toolchain. Counters stay in a mapped profile when a sandbox worker is killed, so its executed code still
counts. Existing `RUSTFLAGS` or the higher-precedence `CARGO_ENCODED_RUSTFLAGS` are preserved when adding relocation.
See [LLVM's continuous profiling documentation](https://clang.llvm.org/docs/SourceBasedCodeCoverage.html#running-the-instrumented-program).
`--profile-mode ordinary` selects exit-time profiling for diagnostics; killed workers can lose their counters in that
mode. Other platforms default to ordinary mode; continuous mode is verified and accepted only on Linux.

Continuous reports go to `target/coverage/continuous/<selection>/llvm.json` and `summary.json`, with instrumented builds
in `target/coverage-continuous-build`. Ordinary mode keeps separate reports in `target/coverage/<selection>/` and builds
in `target/coverage-build`. One crate uses its name, the full workspace uses `all`, and long partial selections use a
short hash. The summary records every selected package and ranks source files by uncovered lines, functions and regions.
Measurements serialize on one lock across both modes. Before each run, the wrapper clears workspace artifacts from
the instrumentation build so LLVM cannot count obsolete code embedded in an unselected consumer; third-party builds
remain cached. `--webrtc-cache DIR` passes an existing SDK with `include/` and
`lib/libwebrtc.a` to the upstream build as `LK_CUSTOM_WEBRTC`; relative paths resolve from the caller's directory.
Choose the SDK version and platform matching the locked dependency. The wrapper does not select or download an SDK
itself, and preserves an existing `LK_CUSTOM_WEBRTC` when this option is absent. `--report-only` rechecks the selected
mode's existing export without running tests; use a fresh measurement for change validation. Every executable selected
`src/**/*.rs` must appear in the LLVM export, including
zero-hit files: missing files fail even with `--no-gate`, so omitted feature-gated code cannot silently inflate
coverage. `coverage.toml` lists individually reviewed declaration/type-only files and separate unit-test modules that
LLVM does not map because `cargo-llvm-cov` filters test filenames such as `tests.rs`. Each entry records its SHA-256
and reason; test modules also pin the file that includes them under `cfg(test)`. A macro invocation whose executable
bodies are mapped at its definition pins that definition's file, which remains required in the report. A content
change invalidates the review and fails the report until inspected again. The summary lists these audited unmapped
files explicitly. If LLVM supplies a mapping for one, its counts still contribute to the totals; the review never
discards reported executable code.

Stable Rust supplies line, function and region coverage here; regions are not statements or branches. Inline unit
test functions in `src/` also appear in LLVM's source totals. Measurement uses default features and the
features enabled by development dependencies, not a merged feature matrix. Code behind `test-support`
or other optional features still needs appropriate mock-backed variant measurements before claiming full coverage.
The wrapper never enables `live` and removes live-test and external TURN-server environment variables. Browser and
GUI tests need the local dependencies below; the wrapper sets `PROTO_LAB_REQUIRE_CHROME=1 GPUI_SMOKE_REQUIRE=1`
so missing dependencies fail rather than skip tests. Never run tenant activity for coverage.

Coverage builds also make the profiling output directory writable inside WebKit's subprocess sandbox; otherwise the
extension cannot persist its profiles in the host's output directory. Ordinary builds do not add this
directory. The extension's standalone suite shares the sign-in window's offline sandbox scenarios to exercise its real
WebKit callbacks, alongside socket, protocol and GLib boundary tests.

The automatic `teams-auth` private-keyring test requires `/usr/bin/dbus-run-session`, `/usr/bin/gnome-keyring-daemon`
and `/usr/bin/kill`. It starts a private bus and keyring service with temporary HOME/XDG directories, without using
the desktop keyring. The separate manual user-keyring test remains ignored by default.

`cargo test --workspace` is offline: native APIs and calls use `teams-mock`, browser captures/holds use local
pages in Chrome, and GUI/media tests use their private sandbox. No personal files, profiles, credentials or keyring
are needed. The automatic auth keyring test uses a private bus/keyring under temporary HOME/XDG; the separate
user-keyring test is ignored by default.

| variable / flag | effect |
|---|---|
| `PROTO_LAB_CHROME=<binary>` | browser for offline tests; defaults to the harness's pinned install |
| `PROTO_LAB_REQUIRE_CHROME=1` | missing Chrome fails instead of skipping |
| `GPUI_SMOKE_REQUIRE=1` | missing Weston/niri/private bus/PipeWire dependencies fail instead of skipping |
| `TEAMS_WPE_TEST_SKIP_DMA=1` | CPU CI omits only native WPE's real DMA subcase; runtime source remains counted; unset locally |
| `QA_MODEL_RUN_SKIP_GPU=1` | CPU CI: `qa_model_run_call_window` passes after call 1 when no GPU thread starts; unset locally, so a GPU that does not start fails |
| `QA_QUIT_SKIP_GPU=1` | CPU CI: `qa_quit_gpu_setup_window` and `sigterm_quit_window` record a quit with no GPU setup thread, not a failure; unset locally |
| `WGPU_BACKEND=vulkan` | CPU CI uses Mesa Lavapipe; sandbox forwards this graphics setting |
| `--features live` and `PROTO_LAB_LIVE=1` | explicitly enable proto-lab's optional auth live test; use the live lock and outer timeout |
| `TEAMS_APP_LOG=<level>` | diagnostic level for a client run; debug logs remain private |
| `TEAMS_MEDIA_TURN_SERVER`, `TEAMS_MEDIA_TURN_USER`, `TEAMS_MEDIA_TURN_PASSWORD` | optional explicit real TURN relay tests, outside the ordinary offline gate |
| `GPUI_BENCH_GPU`, `GPUI_BENCH_SECONDS`, `GPUI_BENCH_UPLOAD`, `GPUI_BENCH_OUT` | standalone video-grid benchmark settings |

Every GUI test uses its own headless Weston/niri compositor, private bus and no-op URI opener. PipeWire tests use
private synthetic microphones/speakers/cameras; host-session canaries check isolation. The native WPE tests use
synthetic pages in worker/in-process SHM and real DMA modes. DMA needs a working render node/EGL driver; no external
page or network service is used. Coverage explicitly requires browser and sandbox dependencies.

### Known flakes under load

Chrome startup and `browser::a_browser_that_exits_early_is_reported` can fail on timing under load. Rerun the failed
test alone to establish its cause; do not treat a lab-contact violation as a timing flake.


### Windows VM runner

Windows lab builds use `pwsh -NoProfile -File scripts/run-lab.ps1 -BuildOnly`; a normal build always sets only the
lab marker, never the personal install marker. The runner also builds the sibling `ngteams-webview.exe` sign-in worker.
Prerequisites are the repository Rust toolchain, MSVC C++/Windows
SDK and the native media development libraries. The display-free `teams-runner` helper has its own bounded build
in `target/runner`; the normally built app goes to `target/lab`.

The media SDK is the official GStreamer MSVC x64 build pinned in
`packaging/windows/media-pins.json`. Install it with `/CURRENTUSER /VERYSILENT /NORESTART /TYPE=devel` into
`windows-deps/gstreamer`, checking the pin's SHA-256 first. Also install the repository toolchain's
`llvm-tools-preview` component and Python 3. The lab build then runs `scripts/package-windows-media.ps1` to assemble
`target/windows-media-runtime`; an existing runtime is verified, never silently replaced. To rebuild it after a
policy/SDK change, retain the old directory for diagnosis and package to a new output directory.

`packaging/windows/gstreamer-plugins.txt` records the production plugin roots. The packager reads normal **and delay**
PE imports with LLVM, copies every non-OS dependency recursively, and refuses anything unresolved. Only the declared
Windows 11 components/API sets remain external; the MSVC CRT comes from VS's x64 redistributable directory. SDK
licenses, exact component versions, the hash-verified Microsoft runtime license and a per-file SHA-256 manifest are
included. `media-pins.json` pins that license's `.docx` URL and SHA-256. If Microsoft moves the file, the packager takes
the `.docx` link from the pinned license-terms page (`vc_license_page`), with the same hash check, and warns to update
the URL. The standard `bin`, `lib/gstreamer-1.0` and `libexec/gstreamer-1.0` layout also works when the SDK is absent.
Lab launches use that private runtime with a per-alias registry. The lab-contact rule still applies to live runs.

The Windows decoder equivalents are libav for AAC/HEVC and dav1d/libav for AV1; WASAPI2 and Media Foundation provide
the native devices. Hardware video decoding remains unranked by the player on both platforms. The Linux WPE
manifest additionally serves WebKit's Web Audio/WebCodecs/MediaRecorder; Windows sign-in uses WebView2. The client's
inline player is for video attachments and recordings. Call RTP, screen capture and background segmentation use
libwebrtc, Windows Graphics Capture and the embedded Rust CPU/wgpu model respectively, with no extra GStreamer
device/effects runtime to install.

`python scripts/make-media-samples.py <directory>` creates 21 disposable FFmpeg test-pattern/tone samples, with no
captured input. Copy that directory into the VM and run
`pwsh -NoProfile -File scripts/test-windows-media.ps1 -Samples <directory>`. This offline console gate checks the
default runtime layout without SDK paths, a fresh complete plugin scan/blacklist, each plugin's actual path, native
device and decoder factories, every generated container/codec, and the real player's MP4/fragmented-recording and
background-effects tests. It does not capture a physical microphone/camera or reach a tenant. Each process has a
deadline and the build/run stops below 1.5 GiB free; diagnostics remain in the private `target/windows-media-smoke-*`
directory. Targets link sequentially using `cargo rustc --profile test`; only their final links omit the large
native PDBs. Dependencies retain their normal debug settings and compiled/static caches. Run
`python -B scripts/test_windows_media_closure.py` for the display-free PE packaging contracts.

The only Windows UI sandbox authorized for agents is the **win11 VM's interactive console**. After the lab-contact
check, `scripts/run-lab.ps1 a` builds then schedules a Limited InteractiveToken action for the already logged-in
user, without a password. The native console guard refuses an SSH/session-zero window. Provision exactly one lab
account in `%LOCALAPPDATA%/ngteams-lab/a/accounts.toml` first, as on Linux. `-Status` and `-Stop` inspect/stop that
alias; `-TimeoutSeconds 1800` sets its deadline. The VM's normal screenshot/input tools operate its console; never
enter credentials with a typing helper. Use only the authorized VM, never a physical Windows desktop.

`pwsh scripts/provision-lab.ps1 -Command Browser` checks the installed system Edge's Microsoft signature and product
identity. The Windows `proto-lab` command set contains only lab browser verification, native login/provisioning and
read-only reach evidence; Linux keeps its full capture/scenario CLI. Both reuse our CDP connection, login decisions,
redirect catcher, PKCE, identity checks and token publication. Windows launches Edge headless in a separate protected
`%LOCALAPPDATA%/teams-lab/profiles/<a|b|c>` profile, in an atomically assigned kill-on-close job. It never enables
password/debugging input in the shipped WebView2 worker.

After the lab-contact check, prepare `%LOCALAPPDATA%/teams-lab` privately (`teams-runner prepare --directory <path>`),
place the approved roster in `lab.toml`, and transfer only the required lab account entries as `accounts.json` over
scp, never as command text or a password argument. Protect the input file's owner and DACL for the console user and
SYSTEM before transfer; the loader checks the opened handle and refuses broad grants, a different owner or an
unmatched roster email without repairing it. Remove that password input from the VM when validation ends.
`pwsh scripts/provision-lab.ps1 -Command Login -Alias a -NativeAlias <runner-alias>` runs the dedicated one-password
state machine on Microsoft's native authorization page, stops for MFA/rejection, checks the redirect/state/ID token,
and publishes native account/region files and tokens in the VM's `ngteams-lab` Credential Manager namespace. It
never opens the Teams web client. `-Command Auth` instead reuses an already authenticated browser profile without
typing a password. `-Command Refresh` instead completes authz and region publication from a stored refresh token,
after matching the previously verified native identity against the roster; it opens no browser. Tokens remain in the VM.
The scheduled console action is bounded, uses the existing interactive user, owns its browser descendants and holds the same exclusive live lock used by Windows capture tools.

Before starting a signed-in engine, run `-Command Reach -Alias a -NativeAlias <runner-alias> -Chat <checked-chat-id>` under a fresh lab-contact
check. It follows every conversation page and reads actual member lists through the production GET transport;
`reach-a.json` privately records roster completeness and allowed actor labels separately. Only explicitly selected
targets gate the run: incomplete rosters or unlisted people on a selected target fail the operator check. A visible
channel outside the allowed set remains inventory, never a target to open or act in. Review that evidence and any
intended meeting/call participants before
using `run-lab.ps1`; the installed client has the ordinary Teams feature policy.

The runner retains a kernel sharing lock per alias and a shared `%LOCALAPPDATA%/teams-lab/live.lock` for its entire
lifetime and cleanup. Windows capture tools must open the latter with read/write access and no sharing for their
exclusive lock; Linux `flock` and Windows file-sharing locks are separate OS domains. Global alias paths make
worktrees contend for the same lock. It creates the broker pair itself, transfers only the required endpoint and
trace into each child, and keeps its original endpoints alive across restarts. App and broker have private unnamed
kill-on-close Job Objects. Job assignment is atomic with process creation; app restart images and WebView workers
remain in the app job. Cleanup waits until its jobs contain no processes before releasing locks. `holder.log` and
`trace.jsonl` are private and retained; they are never repository artifacts.

For an **already installed** personal Windows executable, `scripts/run-personal-read-only.ps1 <upn> -App C:/path/to/ngteams/bin/ngteams.exe` uses the same VM console, the app's consistent snapshot and its get-only broker. It does
not build, install or sign in the personal client. Snapshot data is under `%LOCALAPPDATA%/ngteams-read-only/run/`,
removed after orderly completion or `-Stop`; a failed/crashed run retains diagnostic evidence until stopped.
It uses the installed package's adjacent media runtime and manifest.

Offline lifecycle tests use a tiny synthetic native executable, no GUI, network or credentials:
`cargo test -p teams-runner` and `scripts/test-windows-runner.ps1 -Runner <absolute-helper.exe>`. The latter adds
actual CLI dispatch and console scheduling in the VM; `-SkipConsole` checks only the display-free paths on hosted CI.


### Windows sign-in checks

`teams-signin` selects native WebView2 on Windows; Linux retains the offscreen WPE worker. The native worker uses
private standard-stream pipes to the same in-process guard, starts in a private kill-on-close job, and receives
neither the broker nor view-trace handles. Its private, InPrivate browser profile is deleted after every browser
process exits, including readonly Chromium cache metadata. Environment and registry overrides that could change
the browser or proxy are refused. Request filters cover every document/worker source; response interception adds
CSP restrictions, and document-created scripts remove unguarded network constructors in every frame. Proxy
settings remove Chromium's implicit loopback bypass. TLS errors, ambient HTTP authentication, client certificates,
external protocols, permissions, popups and downloads are refused in production.

The Windows lab runner still requires the authorized VM console and the usual contact check for a live app run.
For an offline native sign-in check, run `pwsh -NoProfile -File scripts/test-windows-signin.ps1` in that VM. It
builds the test harness, then schedules its GUI in the existing Limited InteractiveToken console. `-HoldForShot`
keeps the synthetic page visible longer for a VM screenshot. It uses only a self-signed numerical-loopback HTTPS
fixture: the test-support worker permits that certificate alone, without changing Windows trust. The production
proxy configuration is used even for loopback. Assertions cover per-request logging, allowed and denied POSTs,
synchronous/POST redirects, main/frame/immediate-about-blank constructor restrictions, immutable restrictions,
proxy tunnel counts, redirect-code redaction and profile/process cleanup. Synthetic evidence stays in the ignored
`target/windows-signin-smoke-*` directories. No account, credential or tenant is used.

Display-free Windows checks use `cargo test -p teams-signin --lib --test gate --test native_worker` and
`cargo test -p teams-app --test classify --test signin_bound`.
The normal lab application builds and opens the native Microsoft sign-in page. Signed-in feature validation is separate from these offline synthetic contracts.

### Windows application contracts

`pwsh -NoProfile -File scripts/test-windows-app.ps1` builds and executes the synthetic app and UI contracts in the
authorized win11 console. `-Group app`, `-Group ui` or `-Group scenes` selects app contracts, shared model/view contracts
or real rendered scenes. `-Only` accepts exact inventory keys such as `ngteams-test-descriptors` or
`teams-ui-scene-font_styles` to rerun failed targets. The app and UI groups discover their shared integration tests
from each crate's test directory, including calls, calendar and control events; Linux compositor/bus harnesses and
the separately driven native Windows fixtures are excluded from that discovery. It checks actual native descriptor
ownership/inheritance and restart, account/sign-in persistence, read-only and lab broker behavior, startup, control
IPC and handoff, settings privacy and the translation/correction/recap models and views. All identities and services
are synthetic; no installed AI tool or tenant is reached. Its evidence and executable inventory stay under a private
`target/windows-app-smoke-*` directory. Builds retain dependency debugging and omit only each selected test image's
final PDB; deadlines, the 1.5 GiB free-space guard and scheduled-task cleanup cover each run.

Fake CLI protocols use the same scripts on both platforms. Windows launches them through native `.cmd` shims, with
Git for Windows' `Program Files/Git/bin/bash.exe` interpreting the synthetic protocol. This exercises the app's actual
prompt-file adaptation and process-tree cancellation; process liveness is checked in Bash's PID namespace before
and after cancellation. The Trouter production-dependency contract uses Git's `usr/bin/timeout.exe` for the same
300-second child deadline as Linux. Windows privacy assertions inspect actual ACL grants, and publication-failure tests use
native file-sharing rules. Chat list, notes, meetings, recap, channels, workflows and font-style scenes share their
real rendering code in `tests/support/scenes/`; their small fixture boundary selects the private compositor or native Windows window capture
and close. Windows snapshots verify the child executable and console session, refuse an overlaid secure desktop,
use physical DPI coordinates and reject client areas clipped by the work area or covered by another input window.
They crop only the foreground client area and retain its process tree until cleanup. `RECAP_PAGES=settings,caption-settings,speed`
selects those recap scene pages on both platforms; the Windows driver passes that selection into its console task.
Font checks use native installed
families, one family per short Windows
window to keep shell overlays outside the measured pixels. The Wayland drag, portal, D-Bus and Linux app-runner
harnesses stay in `tests/support/linux/`; Windows has native desktop/shell/video fixtures. Shared model/view tests
remain available on both platforms. These offline gates do not establish signed-in feature behavior or physical devices.

### Windows video and local tools

`pwsh -NoProfile -File scripts/test-windows-video.ps1` runs a synthetic GPUI video fixture in the authorized win11
console. It uses numerical BGRA quadrants without an account, device or network. It checks that each replacement
uploads one image, repainting reuses it, fully clipped frames submit nothing, and both replacement and hiding evict the previous atlas entry. `-HoldForShot`
keeps the final synthetic frame visible briefly and saves its foreground client area as `frame.png` in the private run directory. The pinned Windows GPUI crate has a test-support atlas inspection patch, verified by `scripts/vendor-crates.sh --check`, so these checks query the actual DirectX atlas. Linux retains its persistent external
surface and GPU completion trace; Windows records `video-tile submitted` after a successful image paint because
GPUI's image API has no GPU-completion callback. Neither means a remote participant received a frame.

Local AI tools are discovered as native executables or Windows npm `.cmd`/`.bat` shims. Their arguments use the
standard library's native escaping. Each command starts suspended, enters a private non-breakaway job, then resumes;
closing the owner terminates its descendants even after the first process exits. Model caches use `USERPROFILE`
on Windows. Claude batch shims receive multiline instructions through its documented `--system-prompt-file` option
in a private temporary directory, removed after its process tree exits. Settings, recap summaries and print pages use the platform's private file creation/restriction helpers;
print links use encoded file URLs, including Windows drive paths.

Both GUI executables embed the application icon, share an explicit Windows taskbar identity and use the Windows
GUI subsystem. The complete debug application exceeds MSVC's PDB debug-record limit (LNK1140) with the full media/AI
and UI dependencies even with line tables only. Its Windows final link omits the PDB; runtime diagnostic logging
is unchanged. Linux and dependency/test debugging retain their usual settings. Release builds already omit debug
information. Signed-in application flows remain a separate gate; release packaging is described below.

The initial sign-in installs the same private diagnostic logger before opening its page. Chromium rejects an
explicitly empty response phrase when a paused response's headers are continued; HTTP/2 can supply that empty
field. The response policy omits it and lets Chromium supply the status's standard phrase, preserving the original
status and headers plus the additional restrictions. The native HTTPS contract includes an empty-phrase response.

Windows desktop integration uses WinRT toasts and the native notification area rather than a session bus.
The same notifier handles mentions, collapsed messages, translations, focused-chat suppression and notification
settings on both platforms. Notification IDs are shared across accounts; activations are handed to the existing account/chat/channel and
explicit Answer/Decline handlers. Windows receives fixed action names, opaque per-run/per-notice keys and numeric
tags, with escaped plain display text; notification content never enters the view trace. The unpackaged app registers
its name/icon, matching Start-menu shortcut and COM activation class under its per-user AppUserModelID. COM callbacks
queue only arguments; the notification thread validates the identity, notice generation and fixed action before
routing it. Replaced, withdrawn, foreign and unknown activations are ignored.
Lab and read-only processes use distinct temporary identities and shortcuts, so concurrent runners do not share a
COM endpoint or alter the installed client's shell registration. Those temporary registrations are removed on
shutdown. The same selected identity groups the main window and its native sign-in worker, including the first
sign-in before a main window exists. Message sounds follow Windows notification preferences; the app's ringer owns call audio.
The running app owns its toasts and withdraws them on normal shutdown. A fresh run never accepts an old call action.
Windows’ COM `-Embedding` startup marker is filtered before argument parsing; other arguments, including all lab and
read-only runner requirements, still pass through the ordinary command line checks.

The Windows tray offers Open Teams and Quit. Its icon and taskbar overlay follow the combined unread-chat count,
including a main window reopened from the tray; the icon re-registers after Explorer restarts.
The main HWND also forwards `TaskbarButtonCreated` to the tray thread, which reapplies the current unread overlay
when Explorer has recreated that button. Without a tray item,
closing the main window retains the existing quit behavior. Read-only mode creates no tray item. Native shell work
runs on dedicated threads and returns actions to GPUI; it builds no Teams requests.

`scripts/test-windows-desktop.ps1` runs account-free toast/history, native toast action, tray callback and taskbar contracts in the
explicitly authorized win11 console. It never signs in or opens a microphone or camera. Like the other native fixture
runners, it creates only a Limited InteractiveToken task and removes that task when the bounded run ends.

The shell fixture requires visible synthetic message and incoming-call toasts: body, Answer and Decline each invoke
the native shell control and must return the exact notification ID/action through COM. UI Automation examines only
immediate desktop children to locate toast roots, then searches their trees for the exact synthetic title. It waits
for visible controls and stable geometry before the console helper captures that verified rectangle. A history entry
alone cannot pass. The fixture also tests stale/foreign COM arguments, history replacement and withdrawal, tray
callbacks and taskbar APIs.

`scripts/test-windows-shell.ps1` exercises the production GPUI Desktop over two synthetic accounts in that console.
It checks real window activation after minimizing, close to tray, the visible native tray/menu's Open Teams action,
window recreation with its selected account and theme, account-specific settings/chat routing, and combined unread
counts. It withdraws only its own tray icon and sends `TaskbarCreated` synchronously to its own HWND, requiring the
icon to return before it can open the menu. Explorer itself is never restarted. The window procedure queues sent
shell callbacks/broadcasts as well as posted ones: `GetMessage` dispatches sent messages without returning them to
the outer loop. The fixture saves the visible tray/menu rectangles, app taskbar button before/after unread changes
and recreation, and the foreground synthetic client in Light/Dark. UI Automation uses bounded provider calls and
known shell HWNDs, with a unique per-run synthetic icon label; capture includes Explorer's layered windows.
Pass `-Executable <absolute-native_shell-test.exe>` to rerun an already-built fixture. Its GUI subsystem prevents a
driver console from taking focus away from the popup. Signed-in application flows remain a separate Windows gate.

`scripts/test-windows-file-drop.ps1` drags two made-up files from a real File Explorer window onto a chat's message
box (the `native_file_drop` fixture: a real GPUI window and OLE drop target over the fake engine) in that console. UI
Automation finds the files in Explorer, `SendInput` drags them, and the fixture must show the drop highlight and stage
both files. `-Executable <absolute-native_file_drop-test.exe>` reruns a built fixture.


### Windows release packaging

The Windows job in `.github/workflows/release.yml` builds the install-marked app, `ngteams-webview.exe` and
`ngteamsctl.exe` on `windows-2025`, using the same workspace-version/run-number and source commit as Linux.
Both build jobs have read-only permissions. The publish job requires both artifacts and runs only for
`refs/heads/main`; a branch dispatch builds artifacts without publishing. The Windows zip joins the Linux assets
in the release's checksums and build-provenance attestation. No agent builds the install-marked client locally.

`scripts/release-windows-deps.ps1` installs the hash-pinned GStreamer development SDK. After the hosted binaries
are built, `scripts/package-release-windows.ps1 -Binaries target/release -Version <major.minor.patch.run> -Commit
<full-commit>` assembles the verified media closure, collects notices from the resolved Windows Cargo graph and
libwebrtc, and stages all three executables under `bin/`. `scripts/windows-release.py` checks every PE's ordinary
and delay imports against that private tree, and that `ngteams.exe` reserves 8 MiB for its main (GPUI) thread's
stack, as Linux gives it, instead of MSVC's 1 MiB default. `PACKAGE-MANIFEST.json` hashes every shipped file, including the
unchanged media manifest. By default the media closure uses a unique system temporary directory, removed after
packaging, outside Cargo's `target/` tree. A restored rust-cache may contain an empty old `target/windows-media-release`
directory; the packager never consults it. An explicit `-Runtime` remains a verified caller-owned input.
Missing/extra/changed files, unresolved DLLs and stale plugin roots fail packaging;
staging and the archive must fit above the existing 1.5 GiB disk guard.

The zip contains Windows PowerShell 5.1-compatible `Install.ps1` and `Unregister.ps1`. Setup verifies the extracted
tree, copies it to a versioned per-user program directory, creates a Start shortcut and registers an available
MSTeams handler through Windows Default Apps capabilities. It does not replace the current default or start the
client. The first normal startup adds the shortcut's notification properties and COM registration. Setup detects
WebView2 using Microsoft's documented per-user/per-machine registry values; if missing it downloads the official
Evergreen bootstrapper, checks its Microsoft Authenticode signature and runs its bounded per-user installation.
Unregister removes only metadata still pointing at that package version and retains account files/credentials.
See the [Microsoft deployment guide](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution).

`python -B scripts/test_windows_release.py` exercises real x64 PE delayed/transitive dependencies, archive contents,
metadata, corruption, missing binaries, existing-output protection and the disk guard. The workflow also unpacks
and verifies its zip, checks build identity and CLI help, and runs `Install.ps1 -VerifyOnly`. No GUI, account,
installer execution or tenant access is needed for these checks. Agents can package normally built lab binaries
with the same scripts and `-Runtime target/windows-media-runtime`; they never install or start them as a personal
client. The signed-in VM checks and physical device/GPU limits remain separate from package integrity.

### macOS host runner

The macOS port (Apple silicon, macOS 14 or later) is debugged on a Mac over SSH; its logged-in console is this port's
GUI place, as the win11 VM's console is Windows', only through the lab runner below ([AGENTS.md](../AGENTS.md)'s
sandbox rule): lab-marked builds; lab accounts within the [lab-contact rule](lab-rules.md) (or a synthetic alias);
never the user's own account or its Keychain items; short runs, every window and process closed after. Prerequisites
there: Xcode's command line tools (the `security`, `codesign`,
`iconutil` and `hdiutil` tools; GPUI compiles its Metal shaders at run time, so no Metal Toolchain), rustup with the
repository toolchain, Python 3, and GStreamer's official macOS runtime in a private prefix:

```sh
scripts/macos-gstreamer.sh ~/ngteams-agent/gstreamer      # pinned in packaging/macos/media-pins.json, no admin
export PKG_CONFIG_PATH=~/ngteams-agent/gstreamer/lib/pkgconfig
```

The runtime package has no pkg-config files (GStreamer's devel package, which has them, hard-codes
`/Library/Frameworks`), so the script writes the few the Rust bindings ask for. Its libraries are named `@rpath/...`:
a development binary or test finds them with `DYLD_FALLBACK_LIBRARY_PATH=<prefix>/lib` (the lab runner sets it),
`ngteams.app` through its own rpath; GStreamer finds its plugins beside its library. Bring the branch over as for the Windows VM: a
`git bundle` copied with `scp` into a directory of your own on the Mac (or `git fetch` from it over SSH), never a push
to GitHub. Mac disks are small: use one `CARGO_TARGET_DIR`, `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=0`.
A lab build needs ~7.5 GB free at its peak (with less, its last link or strip fails and leaves a broken program, which
`run-lab-macos.py` refuses and removes for the next build). Each test command below needs up to ~8 GB in a fresh
target dir, and several sharing one dir pass 9 GB: run them one at a time and delete the target dir between.

```sh
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked -p teams-platform -p teams-log -p teams-store -p teams-auth -p teams-ctl -p teams-runner \
    -p teams-update -- --test-threads=1
NGTEAMS_KEYCHAIN_TESTS=1 cargo test -p teams-auth --lib keychain   # needs an unlocked login keychain (not over SSH)
scripts/run-lab-macos.py --build-only                     # lab-marked ngteams and ngteams-webview in target/lab
scripts/run-lab-macos.py --build-only --server            # ngteams-server and ngteamsctl too, for a srv alias
```

The call tests (`teams-media`, and `teams-core --test calls`) open many sockets and load GStreamer. Run them so:

- Set `ulimit -n 4096` first. An SSH shell starts at 256. At that limit the share and group tests fail with
  "no relayed candidate" or "Too many open files".
- Do not use `/usr/bin/timeout`. SIP protects it, so macOS removes `DYLD_FALLBACK_LIBRARY_PATH` from what it starts,
  and the test cannot load GStreamer. Use a watchdog of the shell: start `cargo test` in the background, then kill
  it after the limit if it did not stop.
- Every macOS link must have `-ObjC` (`.cargo/config.toml`). Without it, the first libwebrtc factory aborts with
  `+[NSString stringForStdString:]: unrecognized selector`. If you set `RUSTFLAGS`, add `-C link-arg=-ObjC` to it:
  the build script of `teams-media` stops a macOS build without it.
- On a Mac with VPN interfaces (`utun`), run `teams-core --test calls group::` with `--test-threads 1`. TURN
  allocations from those interfaces to the loopback relay of the tests get no answer. Two group tests that start
  together can then fail.

```sh
ulimit -n 4096
export DYLD_FALLBACK_LIBRARY_PATH=~/ngteams-agent/gstreamer/lib
cargo test -p teams-media --test share & pid=$!
( sleep 1200; pkill -TERM -P $pid; kill $pid ) & watchdog=$!
wait $pid; rc=$?; kill $watchdog 2>/dev/null; (exit $rc)
```

What macOS has of its own: data and config under `~/Library/Application Support/ngteams/{data,config}` (the lab's
aliases in `ngteams-lab/<alias>/` beside it), the control socket under `$TMPDIR/ngteams/`, credentials as Keychain
generic passwords (service `<namespace>: <audience>`, account the UPN; `crates/teams-auth/src/secrets/macos.rs`), the
sign-in window in the `ngteams-webview` worker (`WKWebView` on a non-persistent store whose proxy is the host gate;
`crates/teams-signin/src/macos/`), devices through GStreamer's `osxaudio` and `avfvideosrc` on the Windows backend
(`crates/teams-media/src/devices/native.rs`), video through GPUI's image path, and the background-effects model on
Metal. Linux-only crates (WPE, the UI sandbox) compile to nothing there. The desktop (`crates/teams-ui/src/desktop/
macos.rs`, `crates/ngteams/src/mac_app.rs`): notifications the app posts to the `UNUserNotificationCenter` with the
banner's picture as an attachment, while GPUI's binding hands back responses and dismissals (only for the app started
from `ngteams.app`; a bare binary gets none), the unread total on the Dock badge, the Dock in the tray's place
(closing the main window keeps the app, a Dock click shows it again), the menu bar (⌘Q, ⌘H, ⌘M, ⌘W) and
`AppKit`'s terminate (the Dock's Quit, a logout) routed through the app's own quit. Shortcuts bind
with teams-ui's `secondary!` macro (⌘ on macOS, Ctrl elsewhere, chosen at build time); the message box adds
macOS's ⌥/⌘ arrow keys.

`scripts/run-lab-macos.py <alias>` runs a lab alias on the console: lab-marked builds only, its broker and app on a
private socket pair, `--shot <name>` saving the run's own windows (`screencapture -l`, which needs the Screen
Recording permission for the SSH session's process), `--status` and `--stop`; the app serves its control socket where
`ngteamsctl --lab <alias>` looks for it; runs are short and every process stops with the run. State the lab-contact check before a run of a lab account; a synthetic alias (an `example.invalid`
account, no tokens) stops at the sign-in window and reaches nobody. A `srv-*` alias (`srv-a`, `srv-b`, `srv-c`) is a
synthetic user on an own server that the runner starts on loopback, as `scripts/run-lab.sh` does on Linux. Its
data, CA and user passwords are in `.srv-server/` beside the aliases. The runner signs the alias in before the window
opens, and stops the server when the last srv alias stops. Its lab-contact check is local: the srv users on that
server. The build makes the sign-in worker in a `cargo build` of its own. In one build with `ngteams`, Cargo turns on
the calls of `teams-core` for the worker too, and the worker then links GStreamer. The app starts the worker without
`DYLD_*`, so a development worker that links GStreamer aborts at launch. The runner refuses such a worker. Lab devices
stay refused on macOS (no device sandbox). With `--app`, the runner takes only a lab bundle (below) and takes it out of LaunchServices after the run.
On a locked console (the usual state over SSH) `AppKit`'s close animation never ends, so the window server keeps
listing a window the app has closed as on screen (CGWindowList), a few points larger; an `--app` run turns the lab
bundle's window animations off while it runs, so check windows opening and closing on such a run.

A lab account is signed in by the lab tooling, as on Linux; nobody types a password into the app:

```sh
cargo build --locked -p proto-lab --target-dir target/lab
# ~/.config/teams-lab/lab.toml as on Linux; accounts.json (0600) with only the accounts to sign in
proto-lab chrome install       # the pinned Chrome for Testing for mac-arm64, under ~/.local/share/teams-lab/chrome
proto-lab login a              # headless: the lab password from accounts.json, typed into Microsoft's page
rm ~/.config/teams-lab/accounts.json
proto-lab auth a               # tokens, accounts.toml and region where the Mac lab build reads them
python3 scripts/run-lab-macos.py a --timeout 600
```

`proto-lab auth` on macOS writes the alias to `~/Library/Application Support/ngteams-lab/<alias>/` and its tokens to
the lab keychain, `~/Library/Application Support/ngteams-lab/ngteams-lab.keychain-db`
(`crates/teams-auth/src/secrets/macos_lab.rs`): the `ngteams-lab` namespace never uses the login keychain, which is
locked over SSH. The lab keychain opens with a fixed password, isn't in the user's keychain search list, and its items
are readable by any of the lab's programs (`proto-lab` writes them, the lab build's broker reads them). The lab
browser uses a mock keychain (`--use-mock-keychain`), never the login keychain.

After the run, `--stop` it, then remove what the sign-in made: the alias
(`rm -rf ~/Library/Application\ Support/ngteams-lab/<alias>`), its tokens (the lab keychain file, or one alias's
items with `security unlock-keychain -p ngteams-lab <keychain>` and `security delete-generic-password -a <upn>
<keychain>` until none is left), the browser profile, captures and Chrome under `~/.local/share/teams-lab/`, and
`~/.config/teams-lab/`.

`scripts/package-macos.sh --binaries <dir> --gstreamer <prefix> --version <v> --out <dir>` assembles
`ngteams.app` (the three binaries, the runtime's libraries and the plugins `packaging/macos/gstreamer-plugins.txt`
names under `Contents/Frameworks/gstreamer` (a plain folder: codesign takes a `.framework` only in its bundle form), the Teams-derived icon, `Info.plist` with the camera and
microphone usage descriptions and the `msteams:` scheme, the release marker the updater reads), signs it and packs
a `.zip` and a `.dmg`: ad hoc, or with `NGTEAMS_MACOS_SIGN_IDENTITY` a Developer ID with the hardened runtime, and
with the `NGTEAMS_NOTARY_*` key notarized and stapled ([CI guide](ci.md#macos-signing)). Ad hoc, a user opens the app
the first time with right-click → Open. Build its binaries first (`run-lab-macos.py --build-only`, then
`cargo build -p teams-ctl --bin ngteamsctl` into the same target dir). Lab-marked binaries (`ngteams --build-marker`
says `lab`) make a lab bundle: id `com.nickalie.ngteams.lab` and no URL scheme, so LaunchServices never hands it a
Teams link or the personal app's notifications. Running a bundle registers it with LaunchServices: take a copy out
with `lsregister -u <ngteams.app>` before deleting it.
