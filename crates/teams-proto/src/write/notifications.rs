//! The writes of the notification settings (`docs/protocol/notification-settings.md`): the whole
//! `userPersonalSettings` object put back, and the follow and unfollow of a person's status. They reach only the
//! account's own settings and contact list, never another person.

use serde_json::json;

use super::{Prepared, Wire};
use crate::endpoint::{Endpoint, Method, Service};
use crate::status_contacts::TAGGED;

/// Replaces the account's complete notification setting, encoded as JSON text as Teams sends it:
/// `PUT v1/users/ME/properties?name=userPersonalSettings` with `{"userPersonalSettings": "<JSON text>"}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetUserPersonalSettings(pub crate::PersonalSettings);

impl Prepared for SetUserPersonalSettings {
    fn wire(&self) -> Option<Wire> {
        Some(Wire {
            raw: None,
            service: Service::ChatService,
            headers: Vec::new(),
            method: Method::Put,
            endpoint: Endpoint::new(["v1", "users", "ME", "properties"]).with_query("name", "userPersonalSettings"),
            body: Some(json!({"userPersonalSettings": self.0.json_text()})),
        })
    }
}

/// Follows a person's status: `POST beta/contactsv3/` with a new contact of the person, tagged [`TAGGED`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowStatus {
    mri: String,
    user_id: String,
}

impl FollowStatus {
    /// The follow of the directory user `mri` (`8:orgid:<object id>`) of the tenant `tenant`; `None` for another MRI
    /// form or an empty tenant.
    #[must_use]
    pub fn new(mri: &str, tenant: &str) -> Option<Self> {
        let oid = mri.strip_prefix("8:orgid:").filter(|oid| !oid.is_empty())?;
        if tenant.is_empty() {
            return None;
        }
        Some(Self {
            mri: mri.to_owned(),
            user_id: format!("OID:{oid}@{tenant}"),
        })
    }
}

impl Prepared for FollowStatus {
    fn wire(&self) -> Option<Wire> {
        Some(Wire {
            raw: None,
            service: Service::MiddleTier,
            headers: Vec::new(),
            method: Method::Post,
            endpoint: Endpoint::new(["beta", "contactsv3"]),
            body: Some(json!({
                "mri": self.mri,
                "names": [],
                "webAccounts": [{"userId": self.user_id, "service": "Profile", "source": "Profile"}],
                "systemTags": [{"displayName": TAGGED}],
            })),
        })
    }
}

/// Stops the follow of a person's status: `PATCH beta/contactsv3/<id>?isConcatenatedId=false`, the tag deleted.
#[derive(Clone, PartialEq, Eq)]
pub struct UnfollowStatus {
    contact: String,
    mri: String,
    default_email: Option<String>,
}

impl std::fmt::Debug for UnfollowStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnfollowStatus")
            .field("contact", &self.contact)
            .field("mri", &self.mri)
            .finish_non_exhaustive()
    }
}

impl UnfollowStatus {
    /// The tag delete of the contact `contact` of the person `mri`, with the contact's email address when it has
    /// one; `None` for an empty id or MRI.
    #[must_use]
    pub fn new(contact: &str, mri: &str, default_email: Option<&str>) -> Option<Self> {
        (!contact.is_empty() && !mri.is_empty()).then(|| Self {
            contact: contact.to_owned(),
            mri: mri.to_owned(),
            default_email: default_email.map(str::to_owned),
        })
    }
}

impl Prepared for UnfollowStatus {
    fn wire(&self) -> Option<Wire> {
        let mut body = json!({
            "id": self.contact,
            "mri": self.mri,
            "systemTags": [{"displayName": TAGGED, "action": "Delete"}],
        });
        if let Some(email) = &self.default_email {
            body["defaultEmail"] = json!(email);
        }
        Some(Wire {
            raw: None,
            service: Service::MiddleTier,
            headers: Vec::new(),
            method: Method::Patch,
            endpoint: Endpoint::new(["beta", "contactsv3", self.contact.as_str()])
                .with_query("isConcatenatedId", "false"),
            body: Some(body),
        })
    }
}
