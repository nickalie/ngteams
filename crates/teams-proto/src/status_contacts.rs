//! The status notifications ("Manage status notifications", `docs/protocol/notification-settings.md`): the account's
//! contacts on the middle tier, where a contact tagged `Tagged` is a person whose presence changes the account follows.
//! Teams adds a person with a new tagged contact and removes one with a delete of the tag. These writes reach only the
//! account's own contact list, never the person.

use serde_json::Value;

use crate::{Endpoint, Read, Service};

/// The tag of a followed contact.
pub const TAGGED: &str = "Tagged";

/// How many contacts one read asks for, as Teams asks.
pub const CONTACTS_PAGE: u32 = 200;

/// The account's contacts: `GET beta/contactsv3/?pageSize=200`. This build reads the whole list each time and sends no
/// `deltaToken`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusContactsRead;

impl Read for StatusContactsRead {
    fn service(&self) -> Service {
        Service::MiddleTier
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint::new(["beta", "contactsv3"]).with_query("pageSize", CONTACTS_PAGE.to_string())
    }
}

/// One contact of the account. `Debug` omits the email address.
#[derive(Clone, PartialEq, Eq)]
pub struct StatusContact {
    /// The contact's id on the middle tier.
    pub id: String,
    /// The person's MRI, when the contact names one.
    pub mri: Option<String>,
    default_email: Option<String>,
    /// The contact carries the tag [`TAGGED`]: the account follows the person's status.
    pub followed: bool,
}

impl std::fmt::Debug for StatusContact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusContact")
            .field("id", &self.id)
            .field("mri", &self.mri)
            .field("followed", &self.followed)
            .finish_non_exhaustive()
    }
}

/// A contacts answer in a shape that no capture showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the account's contacts could not be read")]
pub struct StatusContactsError;

impl StatusContact {
    /// A contact as the middle tier gives it; `None` without an id.
    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        let id = value["id"].as_str().filter(|id| !id.is_empty())?.to_owned();
        let followed = value["systemTags"]
            .as_array()
            .is_some_and(|tags| tags.iter().any(|tag| tag["displayName"] == TAGGED));
        Some(Self {
            id,
            mri: value["mri"].as_str().filter(|mri| !mri.is_empty()).map(str::to_owned),
            default_email: value["defaultEmail"].as_str().map(str::to_owned),
            followed,
        })
    }

    /// The contact's email address, which the tag delete sends back.
    #[must_use]
    pub fn default_email(&self) -> Option<&str> {
        self.default_email.as_deref()
    }

    /// The contacts of a list answer (`{"value": [...], "deltaToken": ...}`). An entry without an id is skipped.
    ///
    /// # Errors
    /// Returns [`StatusContactsError`] when the answer has no `value` list.
    pub fn list_answer(body: &[u8]) -> Result<Vec<Self>, StatusContactsError> {
        let answer: Value = serde_json::from_slice(body).map_err(|_| StatusContactsError)?;
        let contacts = answer["value"].as_array().ok_or(StatusContactsError)?;
        Ok(contacts.iter().filter_map(Self::from_value).collect())
    }

    /// The contact that a follow's answer gives back.
    ///
    /// # Errors
    /// Returns [`StatusContactsError`] when the answer is not a contact with an id.
    pub fn created_answer(body: &[u8]) -> Result<Self, StatusContactsError> {
        let answer: Value = serde_json::from_slice(body).map_err(|_| StatusContactsError)?;
        Self::from_value(&answer).ok_or(StatusContactsError)
    }
}
