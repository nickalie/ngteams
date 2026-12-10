//! The app shell without GPUI: what the desktop (`teams-ui`, which re-exports it) and the phone app share above the
//! engine. Nothing here draws.
//!
//! - [`accounts`]: the accounts file and its paths, which the host gives.
//! - [`chat_text`]: the words of a chat list row and a chat's messages: the preview line, names and times.
//! - [`compose`]: the compose box's rules without GPUI: a reply's quote, the kept quotes, the picker and typing limits.
//! - [`sending`]: the outbox rows as a chat shows them: their states, "Send again" and what is out of date.
//! - [`admin`]: what an own server's administrator asks of it (Manage users, Manage apps), and the problems told.
//! - [`settings`]: the settings file's data, its parse and render, and its private I/O.
//! - [`forget`]: one account signed out and forgotten: its tokens, its region and its entry.
//! - [`ai`]: the AI choices the settings keep (the providers, their kinds, the model of each work).
//! - [`languages`]: the languages captions, chats and drafts are translated into.
//! - [`own_admin`]: an own server's account management: its first administrator, a password that must change, and
//!   the [`admin`] calls of a running account.
//! - [`own_prompt`]: what the sign-in screen asks about an own server, without the screen.
//! - [`reactions`]: the reaction keys Teams offers, as the message hover bar's settings keep them.
//! - [`signin`]: the sign-in steps of an account, over the window the host gives ([`signin::SignInWindow`]).
//! - [`signin_bound`]: the hosts, request rules and host gate that bound a Microsoft sign-in page.

pub mod accounts;
pub mod admin;
pub mod ai;
pub mod chat_text;
pub mod compose;
pub mod forget;
pub mod languages;
pub mod own_admin;
pub mod own_prompt;
pub mod reactions;
pub mod sending;
pub mod settings;
pub mod signin;
pub mod signin_bound;
