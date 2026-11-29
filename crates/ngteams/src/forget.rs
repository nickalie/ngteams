//! `ngteams --forget <UPN>`: the steps are `teams_app::forget`'s, shared with the phone app.

pub use teams_app::forget::{ForgetError, Forgot, forget};
