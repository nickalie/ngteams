//! `teams-mobile`: the phone app's Rust facade. The Android app reaches it through `UniFFI` (proc macros, library
//! mode); the crate's own `uniffi-bindgen` binary (feature `bindgen`) writes the Kotlin bindings over the built
//! library. It holds no engine logic: the engine is `teams-core`'s, the app shell `teams-app`'s, and this crate only
//! converts their types to FFI records and runs them.
//!
//! - [`Mobile`]: one per process ([`Mobile::start`]). It holds the account set, one engine per account as on the
//!   desktop, all accounts side by side on one call floor, and the own-server sign-in steps.
//! - [`AccountSession`]: one running account. Its events come by pull ([`AccountSession::next_events`]), never by
//!   callback, as coarse [`Change`]s: the app asks again when one comes.
//! - [`AccountSession::chats`] and [`AccountSession::open_chat`]: the chat list and one open chat ([`ChatView`]), read
//!   only, their words and times made here (`teams_app::chat_text`), a message's rich text made flat for drawing
//!   ([`Block`]); [`AccountSession::picture`]: a message's picture through the engine's download path.
//! - [`Mobile::microsoft_sign_in`]: a Microsoft 365 sign-in in the app's `WebView` ([`MicrosoftSignIn`]), bound to the
//!   desktop's sign-in hosts and guarded by its rules.
//! - [`AccountSession::teams`] and [`AccountSession::open_channel`]: the teams list and a team's channel, its posts
//!   and their threads ([`AccountSession::open_thread`]) in the same [`ChatView`]; [`AccountSession::team_picture`].
//! - [`MobileError`]: the one error of the facade. No error carries a token, a code or a URL with a code.
//! - [`themes`]: the theme catalog, from the same constants as the desktop's.
//! - [`Mobile::first_run`], [`Mobile::choose_first_run`] and [`Mobile::confirm_first_run`]: the first run's screen of
//!   the desktop, in its settings file.
//!
//! **Threads.** The facade owns one tokio runtime with two workers for the event pumps. The sign-ins, the account
//! files and the starts and stops of the engines run on its blocking threads, because they read files and the
//! platform's key. Each engine keeps its own thread and runtime. No call blocks its caller: a call that does I/O is
//! async (a Kotlin `suspend` function), and every other sync call is pure, except [`Mobile::start`]: once per
//! process it builds the runtime and opens the log, so call it off the main thread.
//!
//! **Builds.** Without features the library has the chats and no call media. The `calls` build links the engine's
//! call media (libwebrtc, and AAudio on Android) and initializes libwebrtc at the load, but the engines still start
//! without calls: the facade does not give them devices yet. On Android the app loads the library with
//! `System.loadLibrary` first, so that its load initializes the platform's TLS verifier and, with `calls`, libwebrtc
//! (`android.rs`).
//!
//! **Tokens.** The secret store is the sealed-file store of `teams-auth`, sealed by the platform's key
//! ([`Platform::seal`]: the Android Keystore). The platform seals and opens the token bytes, so a token crosses the FFI
//! only into [`Platform::seal`] and out of [`Platform::open`]; no other call carries one.

uniffi::setup_scaffolding!();

#[cfg(target_os = "android")]
mod android;
mod chat;
mod chat_writes;
mod chats;
mod compose;
mod config;
mod error;
mod first_run;
mod microsoft;
mod mobile;
mod new_chat;
mod own;
mod reactions;
mod rich;
mod session;
mod teams;
mod theme;
mod writes;

pub use chat::{
    ChannelHeader, ChatHeader, ChatItem, ChatPage, ChatView, ClockRecord, MessageActions, MessageRow, Older, REPLIERS,
    Replies, THREAD_TITLE, ViewPlace,
};
pub use chat_writes::{CHANNEL_LABEL, Candidate, EVERYONE_LABEL, PICKER_MAX, Replying, TEAM_LABEL, TYPING_EVERY};
pub use chats::{ChatKind, ChatList, ChatRow, Face, Presence};
pub use compose::{Draft, LinkRange, MarkRange, MentionQuery, MentionRange, MentionTarget, mention_query};
pub use config::{Config, Platform, PlatformError};
pub use error::MobileError;
pub use first_run::{FirstRunChoices, FirstRunStatus};
pub use microsoft::{MicrosoftSignIn, MicrosoftSignInEnd, PageVerdict, SignInPage};
pub use mobile::{AccountInfo, Mobile};
pub use new_chat::PersonChoice;
pub use own::{NewAdminForm, OwnServerForm, OwnSignInEnd};
pub use reactions::{ReactionCategory, ReactionChip, ReactionChoice, reaction_catalog};
pub use rich::{Block, Cell, Mark, Span, TextSize};
pub use session::{AccountSession, Change, ConnectionState, Picture};
pub use teams::{ChannelKind, ChannelRow, LOADING, NO_TEAMS, TeamList, TeamRow, TeamsState, UNREADABLE};
pub use theme::{ThemeRecord, themes};
pub use writes::{Again, SendNote};

/// Whether this library is a `test-support` build, which can sign in at a made-up Entra
/// ([`Mobile::use_test_microsoft`]). The app refuses to run on one, except its `qa` build of the e2e tests.
#[uniffi::export]
#[must_use]
pub const fn test_support() -> bool {
    cfg!(feature = "test-support")
}
