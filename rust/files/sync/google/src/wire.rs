//! Drive's JSON, as far as it is asked for. What is missing or malformed makes a
//! reply unreadable: nothing is filled in.

use crate::Native;
use aulora_drive_sync::{
    Account, Change, ChangePage, CompletedFile, DriveError, Grant, Grantee, Head, Metadata,
    PermissionPage, Reply, RevisionMeta, RevisionPage, Role,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Drive writes 64-bit numbers as strings.
fn number<T: std::str::FromStr>(text: Option<&str>) -> Option<T> {
    text?.parse().ok()
}

#[derive(Debug, Deserialize)]
pub(crate) struct About {
    user: Option<User>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    permission_id: Option<String>,
    email_address: Option<String>,
}

impl About {
    pub fn account(self) -> Reply<Account> {
        let user = self.user.ok_or(DriveError::Unreadable)?;
        Ok(Account {
            id: user.permission_id.ok_or(DriveError::Unreadable)?,
            address: user.email_address.ok_or(DriveError::Unreadable)?,
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Capabilities {
    can_modify_content: bool,
    can_share: bool,
    can_download: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct File {
    id: Option<String>,
    name: Option<String>,
    drive_id: Option<String>,
    trashed: Option<bool>,
    mime_type: Option<String>,
    modified_time: Option<String>,
    capabilities: Capabilities,
    head_revision_id: Option<String>,
    md5_checksum: Option<String>,
    size: Option<String>,
    version: Option<String>,
}

impl File {
    /// Only a file with binary content has all of these (fact A).
    pub fn head(self) -> Option<Head> {
        Some(Head {
            id: self.id?,
            revision: self.head_revision_id?,
            md5: self.md5_checksum?,
            size: number(self.size.as_deref())?,
            version: number(self.version.as_deref())?,
        })
    }

    pub fn completed(self) -> Option<CompletedFile> {
        self.head().map(|head| CompletedFile {
            id: head.id,
            revision: head.revision,
            md5: head.md5,
            size: head.size,
            version: head.version,
        })
    }

    pub fn native(self) -> Reply<Native> {
        Ok(Native {
            name: self.name.ok_or(DriveError::Unreadable)?,
            mime: self.mime_type.ok_or(DriveError::Unreadable)?,
            modified: self.modified_time.ok_or(DriveError::Unreadable)?,
            trashed: self.trashed.ok_or(DriveError::Unreadable)?,
            drive_id: self.drive_id,
            can_download: self.capabilities.can_download,
            can_edit: self.capabilities.can_modify_content,
        })
    }

    pub fn metadata(self) -> Reply<Metadata> {
        let mime = self.mime_type.ok_or(DriveError::Unreadable)?;
        Ok(Metadata {
            name: self.name.ok_or(DriveError::Unreadable)?,
            drive_id: self.drive_id,
            trashed: self.trashed.ok_or(DriveError::Unreadable)?,
            can_modify: self.capabilities.can_modify_content,
            can_share: self.capabilities.can_share,
            google_native: mime.starts_with("application/vnd.google-apps."),
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Revision {
    id: Option<String>,
    modified_time: Option<String>,
    md5_checksum: Option<String>,
    size: Option<String>,
    #[serde(default)]
    keep_forever: bool,
    last_modifying_user: Option<User>,
}

impl Revision {
    pub fn meta(self) -> Reply<RevisionMeta> {
        let meta = || {
            Some(RevisionMeta {
                id: self.id?,
                modified_time: self.modified_time?,
                md5: self.md5_checksum?,
                size: number(self.size.as_deref())?,
                keep_forever: self.keep_forever,
                last_user: self.last_modifying_user.and_then(|u| u.permission_id),
            })
        };
        meta().ok_or(DriveError::Unreadable)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Revisions {
    next_page_token: Option<String>,
    #[serde(default)]
    revisions: Vec<Revision>,
}

impl Revisions {
    pub fn page(self) -> Reply<RevisionPage> {
        let revisions = self.revisions.into_iter().map(Revision::meta);
        Ok(RevisionPage {
            revisions: revisions.collect::<Result<_, _>>()?,
            next: self.next_page_token,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartToken {
    pub start_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Ids {
    #[serde(default)]
    pub ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeEntry {
    file_id: Option<String>,
    #[serde(default)]
    removed: bool,
    file: Option<File>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Changes {
    next_page_token: Option<String>,
    new_start_page_token: Option<String>,
    #[serde(default)]
    changes: Vec<ChangeEntry>,
}

impl Changes {
    pub fn page(self) -> Reply<ChangePage> {
        // Neither token would leave the cursor nowhere to go (fact Q).
        if self.next_page_token.is_none() && self.new_start_page_token.is_none() {
            return Err(DriveError::Unreadable);
        }
        // An entry about a shared drive itself names no file.
        let files = self.changes.into_iter().filter_map(|entry| {
            Some(Change {
                file_id: entry.file_id?,
                removed: entry.removed,
                head: entry.file.and_then(File::head),
            })
        });
        Ok(ChangePage {
            changes: files.collect(),
            next: self.next_page_token,
            new_start: self.new_start_page_token,
        })
    }
}

#[derive(Debug, Deserialize)]
struct PermissionDetail {
    #[serde(default)]
    inherited: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Permission {
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    email_address: Option<String>,
    domain: Option<String>,
    role: Option<String>,
    expiration_time: Option<String>,
    #[serde(default)]
    allow_file_discovery: bool,
    #[serde(default)]
    deleted: bool,
    #[serde(default)]
    permission_details: Vec<PermissionDetail>,
}

impl Permission {
    pub fn permission(self) -> Option<aulora_drive_sync::Permission> {
        let id = self.id?;
        // Without an address it is still somebody who can see the file, and not the same one as
        // the next without an address.
        let named = |name: Option<String>, who: fn(String) -> Grantee| {
            let name = name.filter(|name| !name.is_empty());
            name.map_or_else(|| Grantee::Unnamed(id.clone()), who)
        };
        let who = match self.kind?.as_str() {
            "user" => named(self.email_address, Grantee::User),
            "group" => named(self.email_address, Grantee::Group),
            "domain" => named(self.domain, Grantee::Domain),
            "anyone" => Grantee::Anyone,
            _ => return None,
        };
        let role = match self.role?.as_str() {
            "owner" => Role::Owner,
            "organizer" => Role::Organizer,
            "fileOrganizer" => Role::FileOrganizer,
            "writer" => Role::Writer,
            "commenter" => Role::Commenter,
            "reader" => Role::Reader,
            _ => return None,
        };
        let details = &self.permission_details;
        Some(aulora_drive_sync::Permission {
            id,
            who,
            role,
            expires: self.expiration_time,
            inherited: !details.is_empty() && details.iter().all(|d| d.inherited),
            discoverable: self.allow_file_discovery,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Permissions {
    next_page_token: Option<String>,
    #[serde(default)]
    permissions: Vec<Permission>,
}

impl Permissions {
    /// The account of a deleted one is gone, so it lets nobody in.
    pub fn page(self) -> Reply<PermissionPage> {
        let live = self.permissions.into_iter().filter(|p| !p.deleted);
        let permissions = live.map(|p| p.permission().ok_or(DriveError::Unreadable));
        Ok(PermissionPage {
            permissions: permissions.collect::<Result<_, _>>()?,
            next: self.next_page_token,
        })
    }
}

/// The body of `permissions.create`.
pub(crate) fn grant(grant: &Grant<'_>) -> Reply<Value> {
    let role = match grant.role {
        Role::Reader => "reader",
        Role::Commenter => "commenter",
        Role::Writer => "writer",
        // Never on a copy: it stays its holder's.
        Role::FileOrganizer | Role::Organizer | Role::Owner => {
            return Err(DriveError::Refused(400));
        }
    };
    let mut body = json!({ "role": role });
    let (kind, name) = match grant.who {
        Grantee::User(address) => ("user", Some(("emailAddress", address))),
        Grantee::Group(address) => ("group", Some(("emailAddress", address))),
        Grantee::Domain(domain) => ("domain", Some(("domain", domain))),
        Grantee::Anyone => ("anyone", None),
        Grantee::Unnamed(_) => return Err(DriveError::Refused(400)),
    };
    body["type"] = kind.into();
    if let Some((field, name)) = name {
        if name.is_empty() {
            return Err(DriveError::Refused(400));
        }
        body[field] = name.as_str().into();
    }
    if matches!(grant.who, Grantee::Domain(_) | Grantee::Anyone) {
        body["allowFileDiscovery"] = grant.discoverable.into();
    }
    if let Some(expires) = grant.expires {
        body["expirationTime"] = expires.into();
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse<T: serde::de::DeserializeOwned>(text: &str) -> T {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_head_needs_every_field_and_reads_numbers_from_strings() {
        let whole =
            r#"{"id":"f","headRevisionId":"r","md5Checksum":"m","size":"11","version":"42"}"#;
        let head = parse::<File>(whole).head().unwrap();
        assert_eq!((head.size, head.version), (11, 42));
        // A Docs file has neither MD5 nor head revision.
        assert!(
            parse::<File>(r#"{"id":"f","version":"42"}"#)
                .head()
                .is_none()
        );
    }

    #[test]
    fn a_change_without_a_file_is_kept_as_a_removal() {
        let page = r#"{"newStartPageToken":"9","changes":[
            {"changeType":"file","fileId":"f","removed":true},
            {"changeType":"drive","removed":false}]}"#;
        let page = parse::<Changes>(page).page().unwrap();
        assert_eq!(page.changes.len(), 1);
        assert!(page.changes[0].removed && page.changes[0].head.is_none());
        assert!(
            parse::<Changes>(r#"{"changes":[]}"#).page().is_err(),
            "no token"
        );
    }

    #[test]
    fn a_permission_that_cannot_be_read_hides_nobody() {
        let page = r#"{"permissions":[{"id":"1","type":"user","role":"reader"}]}"#;
        let page = parse::<Permissions>(page).page().unwrap();
        assert_eq!(page.permissions[0].who, Grantee::Unnamed("1".into()));
        let two = r#"{"permissions":[{"id":"1","type":"user","role":"reader","emailAddress":""},
            {"id":"2","type":"group","role":"reader"},{"id":"3","type":"domain","role":"reader"}]}"#;
        let two = parse::<Permissions>(two).page().unwrap();
        let who: Vec<_> = two.permissions.into_iter().map(|p| p.who).collect();
        assert_eq!(who, ["1", "2", "3"].map(|id| Grantee::Unnamed(id.into())));
        let odd = r#"{"permissions":[{"id":"1","type":"planet","role":"reader"}]}"#;
        assert!(parse::<Permissions>(odd).page().is_err());
        let gone = r#"{"permissions":[{"id":"1","type":"user","role":"reader","deleted":true}]}"#;
        assert!(
            parse::<Permissions>(gone)
                .page()
                .unwrap()
                .permissions
                .is_empty()
        );
    }

    #[test]
    fn nobody_is_made_an_owner() {
        let who = Grantee::User("theo@example.test".into());
        let make = |role| {
            let made = Grant {
                who: &who,
                role,
                expires: None,
                discoverable: false,
            };
            grant(&made)
        };
        assert!(make(Role::Owner).is_err() && make(Role::Organizer).is_err());
        let unnamed = Grant {
            who: &Grantee::Unnamed("1".into()),
            role: Role::Reader,
            expires: None,
            discoverable: false,
        };
        assert!(grant(&unnamed).is_err());
        let body = make(Role::Reader).unwrap();
        assert_eq!(
            body,
            json!({"type":"user","role":"reader","emailAddress":"theo@example.test"})
        );
    }
}
