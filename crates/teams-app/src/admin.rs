//! What an own server's administrator asks of it, and what the user is told when the server refuses: the Manage users
//! page ([`UserAdmin`], [`AdminProblem`]) and the Manage apps page ([`AppAdmin`], [`AppProblem`]). The desktop draws
//! them (`teams_ui::user_admin`, `teams_ui::app_admin`), [`crate::own_admin`] answers them.

use teams_auth::admin::{
    AdminApp, AdminError, AdminUser, AppChanges, BotAuthMode, MadeApp, Refusal, TestActivity, UserChanges, UserPage,
    apps_not_served,
};
use teams_auth::secrets::Secret;

/// The shortest password the server takes.
pub const MIN_PASSWORD: usize = 8;
/// What a password shorter than [`MIN_PASSWORD`] is told, wherever one is typed.
pub const SHORT_PASSWORD: &str = "Use a password of at least 8 characters.";
// the words name the minimum: they change with it
const _: () = assert!(MIN_PASSWORD == 8, "SHORT_PASSWORD names another minimum");

/// What the sign-in screen says when the new password is the one that must change.
pub const SAME_PASSWORD: &str = "Choose a password that isn't the current one.";

/// A new account, as the administrator fills it in.
#[derive(Clone, Debug)]
pub struct NewAccount {
    pub upn: String,
    pub display_name: String,
    pub password: Secret,
    pub admin: bool,
    pub must_change_password: bool,
}

/// Why the server didn't do what the administrator asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminProblem {
    LastAdmin,
    UpnTaken,
    InvalidUpn,
    InvalidName,
    WeakPassword,
    /// The account is gone (another administrator deleted it).
    NotFound,
    /// This account isn't an administrator any more.
    NotAdmin,
    /// This account is signed out or disabled.
    SignedOut,
    /// The server asks to wait.
    Wait,
    Unreachable,
    Other(String),
}

impl AdminProblem {
    /// The problem in the user's words.
    #[must_use]
    pub fn words(&self) -> String {
        let words = match self {
            Self::LastAdmin => "This is the server's only administrator. Make another user an administrator first.",
            Self::UpnTaken => "Another user already has this user name.",
            Self::InvalidUpn => "Enter a user name like name@example.com.",
            // the server refuses an empty name and one too long alike
            Self::InvalidName => "Enter a display name of at most 256 characters.",
            Self::WeakPassword => SHORT_PASSWORD,
            Self::NotFound => "This user no longer exists.",
            Self::NotAdmin => "You're no longer an administrator of this server.",
            Self::SignedOut => "You're signed out of this server. Sign in again to manage users.",
            Self::Wait => "The server is busy. Wait a moment, then try again.",
            Self::Unreachable => "The server can't be reached. Check your connection, then try again.",
            Self::Other(said) if said.is_empty() => "The server couldn't do this. Try again.",
            Self::Other(said) => said,
        };
        teams_l10n::tr(words).to_owned()
    }

    /// Its name in the trace.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::LastAdmin => "last-admin",
            Self::UpnTaken => "upn-taken",
            Self::InvalidUpn => "invalid-upn",
            Self::InvalidName => "invalid-name",
            Self::WeakPassword => "weak-password",
            Self::NotFound => "not-found",
            Self::NotAdmin => "not-admin",
            Self::SignedOut => "signed-out",
            Self::Wait => "wait",
            Self::Unreachable => "unreachable",
            Self::Other(_) => "other",
        }
    }
}

impl std::fmt::Display for AdminProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words())
    }
}

impl std::error::Error for AdminProblem {}

impl From<AdminError> for AdminProblem {
    fn from(error: AdminError) -> Self {
        match error {
            AdminError::Refused { refusal, message, .. } => match refusal {
                Refusal::LastAdmin => Self::LastAdmin,
                Refusal::UpnTaken => Self::UpnTaken,
                Refusal::InvalidUpn => Self::InvalidUpn,
                Refusal::InvalidName => Self::InvalidName,
                Refusal::WeakPassword => Self::WeakPassword,
                Refusal::NotFound => Self::NotFound,
                Refusal::NotAdmin => Self::NotAdmin,
                Refusal::AccountDisabled => Self::SignedOut,
                _ => Self::Other(message),
            },
            AdminError::Unauthorized => Self::SignedOut,
            AdminError::Throttled { .. } => Self::Wait,
            AdminError::Http(_) => Self::Unreachable,
            other => Self::Other(other.to_string()),
        }
    }
}

/// An own server's account management as the page asks it. Every call blocks until the server answered: the page
/// calls them off the foreground.
pub trait UserAdmin: Send + Sync + 'static {
    /// A page of accounts whose name or user name holds `query`, after the user name `after`.
    ///
    /// # Errors
    /// [`AdminProblem`], as for every call here.
    fn list(&self, query: &str, after: Option<&str>) -> Result<UserPage, AdminProblem>;
    /// Adds an account.
    ///
    /// # Errors
    /// [`AdminProblem`].
    fn add(&self, new: &NewAccount) -> Result<AdminUser, AdminProblem>;
    /// Changes the account `id`.
    ///
    /// # Errors
    /// [`AdminProblem`].
    fn change(&self, id: &str, changes: &UserChanges) -> Result<AdminUser, AdminProblem>;
    /// Deletes the account `id`.
    ///
    /// # Errors
    /// [`AdminProblem`].
    fn delete(&self, id: &str) -> Result<(), AdminProblem>;
    /// Replaces the password of the account `id`.
    ///
    /// # Errors
    /// [`AdminProblem`].
    fn reset_password(&self, id: &str, password: &Secret, must_change: bool) -> Result<(), AdminProblem>;
}

/// A bot registered from the form, as the administrator fills it in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotForm {
    pub name: String,
    pub description: String,
    pub endpoint: Option<String>,
    pub auth_mode: BotAuthMode,
}

/// What a bot's settings name of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotConnection {
    /// `https://host[:port]`.
    pub origin: String,
    /// The issuer of the server's tokens to bots.
    pub issuer: String,
}

/// Why the server didn't do what the administrator asked of its apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppProblem {
    InvalidName,
    InvalidEndpoint,
    /// The address in the endpoint is on a network the server doesn't send to.
    EndpointNotAllowed,
    /// The address in the endpoint is a cloud metadata address, which the server never sends to.
    EndpointMetadata,
    /// A test activity to a bot that has no endpoint.
    NoEndpoint,
    /// A test activity to an app that is off.
    AppDisabled,
    UnsignedNotAllowed,
    InvalidPackage(String),
    PackageTooLarge,
    /// The package's app is registered already.
    AppExists,
    /// The package's bot is another app's.
    BotExists,
    UnknownUser,
    /// The app is gone (another administrator deleted it).
    NotFound,
    /// The package file couldn't be read.
    File(String),
    /// What the account management says of the account and the server (not an administrator, signed out, …).
    Account(AdminProblem),
}

impl AppProblem {
    /// The problem in the user's words.
    #[must_use]
    pub fn words(&self) -> String {
        let words = match self {
            Self::InvalidName => "Enter a name of 1 to 30 characters.",
            Self::InvalidEndpoint => {
                "Enter the bot's messaging endpoint as a full https address, like https://bot.example.com/api/messages."
            }
            Self::EndpointNotAllowed => {
                "The server doesn't send to this address. Use a public address, or ask the server's operator to allow \
                 the bot's private network."
            }
            Self::EndpointMetadata => {
                "This address is a cloud metadata address. The server never sends to it. Use the bot's own address."
            }
            Self::NoEndpoint => "Set the bot's messaging endpoint first.",
            Self::AppDisabled => "Turn the app on first.",
            Self::UnsignedNotAllowed => {
                "This server takes no unsigned bots. Choose Signed, or ask the server's operator to allow them."
            }
            Self::InvalidPackage(said) if said.is_empty() => "This isn't a Teams app package the server takes.",
            Self::InvalidPackage(said) => return teams_l10n::trf("This app package can't be added: {0}", &[said]),
            Self::PackageTooLarge => "This app package is too large. A package can be at most 5 MB.",
            Self::AppExists => "This app is on the server already.",
            Self::BotExists => "This package's bot belongs to another app on the server.",
            Self::UnknownUser => "One of the people chosen is no longer on the server. Choose again.",
            Self::NotFound => "This app no longer exists.",
            Self::File(said) => return teams_l10n::trf("The file can't be read: {0}", &[said]),
            Self::Account(AdminProblem::SignedOut) => "You're signed out of this server. Sign in again to manage apps.",
            Self::Account(problem) => return problem.words(),
        };
        teams_l10n::tr(words).to_owned()
    }

    /// Its name in the trace.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidName => "invalid-name",
            Self::InvalidEndpoint => "invalid-endpoint",
            Self::EndpointNotAllowed => "endpoint-not-allowed",
            Self::EndpointMetadata => "endpoint-metadata",
            Self::NoEndpoint => "no-endpoint",
            Self::AppDisabled => "app-disabled",
            Self::UnsignedNotAllowed => "unsigned-not-allowed",
            Self::InvalidPackage(_) => "invalid-package",
            Self::PackageTooLarge => "package-too-large",
            Self::AppExists => "app-exists",
            Self::BotExists => "bot-exists",
            Self::UnknownUser => "unknown-user",
            Self::NotFound => "not-found",
            Self::File(_) => "file",
            Self::Account(problem) => problem.kind(),
        }
    }

    /// Whether the server said the account is no administrator any more.
    #[must_use]
    pub fn not_admin(&self) -> bool {
        *self == Self::Account(AdminProblem::NotAdmin)
    }
}

impl std::fmt::Display for AppProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words())
    }
}

impl std::error::Error for AppProblem {}

impl From<AdminProblem> for AppProblem {
    fn from(problem: AdminProblem) -> Self {
        match problem {
            AdminProblem::NotFound => Self::NotFound,
            AdminProblem::InvalidName => Self::InvalidName,
            other => Self::Account(other),
        }
    }
}

impl From<AdminError> for AppProblem {
    fn from(error: AdminError) -> Self {
        if apps_not_served(&error) {
            return Self::Account(AdminProblem::Other("This server doesn't serve apps.".to_owned()));
        }
        let AdminError::Refused { refusal, message, .. } = &error else {
            return AdminProblem::from(error).into();
        };
        match refusal {
            Refusal::InvalidEndpoint => Self::InvalidEndpoint,
            Refusal::EndpointNotAllowed => Self::EndpointNotAllowed,
            Refusal::EndpointMetadata => Self::EndpointMetadata,
            Refusal::NoEndpoint => Self::NoEndpoint,
            Refusal::AppDisabled => Self::AppDisabled,
            Refusal::UnsignedNotAllowed => Self::UnsignedNotAllowed,
            Refusal::InvalidPackage | Refusal::BotChanged => Self::InvalidPackage(message.clone()),
            Refusal::PackageTooLarge => Self::PackageTooLarge,
            Refusal::AppExists => Self::AppExists,
            Refusal::BotExists => Self::BotExists,
            Refusal::UnknownUser => Self::UnknownUser,
            _ => AdminProblem::from(error).into(),
        }
    }
}

/// An own server's apps and bots as the page asks them. Every call blocks until the server answered: the page calls
/// them off the foreground.
pub trait AppAdmin: Send + Sync + 'static {
    /// Every app on the server, by name.
    ///
    /// # Errors
    /// [`AppProblem`], as for every call here.
    fn apps(&self) -> Result<Vec<AdminApp>, AppProblem>;
    /// Registers a bot from the form; its secret comes with it.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn register(&self, form: &BotForm) -> Result<MadeApp, AppProblem>;
    /// Adds the app a Teams app package holds; its bot's secret comes with it.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn upload(&self, package: Vec<u8>) -> Result<MadeApp, AppProblem>;
    /// Changes the app `id`.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn change(&self, id: &str, changes: &AppChanges) -> Result<AdminApp, AppProblem>;
    /// Gives the bot of the app `id` a new secret; the old one stops working.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn new_secret(&self, id: &str) -> Result<String, AppProblem>;
    /// Deletes the app `id`.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn delete(&self, id: &str) -> Result<(), AppProblem>;
    /// A page of the server's accounts whose name or user name holds `query`, after the user name `after`: who may
    /// use an app is chosen among them.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn people(&self, query: &str, after: Option<&str>) -> Result<UserPage, AppProblem>;
    /// What a bot's settings name of the server.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn connection(&self) -> Result<BotConnection, AppProblem>;
    /// Sends the bot of the app `id` a test activity; how the bot answered.
    ///
    /// # Errors
    /// [`AppProblem`].
    fn test_activity(&self, id: &str) -> Result<TestActivity, AppProblem>;
}
