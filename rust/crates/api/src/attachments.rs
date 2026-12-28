//! Uploads, and the files that messages, cards and profiles carry.
//!
//! A client starts an upload, sends its parts with [`part`] in any order and as
//! often as it needs, and finishes it. The answer names the attachment, which a
//! message or a card then takes. Bytes come back through the addresses in
//! [`Attachment`], which end after a few minutes: ask again with [`Get`].
use crate::{Command, Id, Query};
use serde::{Deserialize, Serialize};

/// Every part but the last has exactly this many bytes.
pub const PART: u64 = 4 * 1024 * 1024;
/// A thumbnail is one part, and small.
pub const MAX_THUMBNAIL: u64 = 1024 * 1024;
/// How many [`Get`] answers at once.
pub const MAX_IDS: usize = 200;

/// Who may read an attachment: whoever may read the place it belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Place {
    /// Only the uploader, until it is attached to something.
    Own,
    Channel(Id),
    Board(Id),
    /// The uploader's own picture. Every member sees it.
    Profile,
    /// The workspace's logo. Everybody sees it, also before signing in.
    Workspace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    Original,
    /// A small picture that the client made.
    Thumbnail,
}

impl Variant {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Thumbnail => "thumbnail",
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Original, Self::Thumbnail]
            .into_iter()
            .find(|variant| variant.as_str() == text)
    }
}

/// How many parts a file of this size has. An empty one has none.
pub fn parts(size: u64) -> u32 {
    u32::try_from(size.div_ceil(PART)).unwrap_or(u32::MAX)
}

/// Where to `PUT` one part. The body is the bytes and nothing else.
pub fn part(upload: &Id, variant: Variant, index: u32) -> String {
    format!("/v2/attachments/{upload}/{}/{index}", variant.as_str())
}

/// Where the bytes are, for a token from [`Attachment`].
pub const CONTENT: &str = "/v2/attachments/content";
/// The workspace's logo, for anybody. 404 if there is none.
pub const LOGO: &str = "/v2/workspace/logo";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: Id,
    pub uploader: Id,
    pub size: u64,
    /// `None` if it was stored without one, or can't be opened any more.
    pub name: Option<String>,
    /// What the content is, as far as the server could tell.
    pub mime: Option<String>,
    /// As the uploader measured them, for example `1280x720`.
    pub dimensions: Option<String>,
    pub blurhash: Option<String>,
    pub created_at: i64,
    /// A path on this server. It serves ranges and ends after a few minutes.
    pub url: String,
    pub thumbnail_url: Option<String>,
}

/// Opens an upload. Nothing is visible to anybody before [`Finish`].
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Start {
    pub place: Place,
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub dimensions: Option<String>,
    #[serde(default)]
    pub blurhash: Option<String>,
    /// If a thumbnail comes too.
    #[serde(default)]
    pub thumbnail_size: Option<u64>,
}
impl Command for Start {
    const NAME: &'static str = "attachments.start";
    type Output = Started;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub id: Id,
    pub part_size: u64,
    pub parts: u32,
}

/// What of an upload has arrived, to go on after an interruption.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetProgress {
    pub id: Id,
}
impl Query for GetProgress {
    const NAME: &'static str = "attachments.progress";
    type Output = Progress;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub finished: bool,
    pub original: Vec<u32>,
    pub thumbnail: Vec<u32>,
}

/// Every part has arrived. From here on the attachment can be used.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Finish {
    pub id: Id,
}
impl Command for Finish {
    const NAME: &'static str = "attachments.finish";
    type Output = Id;
}

/// Gives an upload up, or an attachment that nothing uses yet.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Discard {
    pub id: Id,
}
impl Command for Discard {
    const NAME: &'static str = "attachments.discard";
    type Output = ();
}

/// Attachments by ID. Those that are gone or hidden are left out.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Get {
    pub ids: Vec<Id>,
}
impl Query for Get {
    const NAME: &'static str = "attachments.get";
    type Output = Vec<Attachment>;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetLimits {}
impl Query for GetLimits {
    const NAME: &'static str = "attachments.limits";
    type Output = Limits;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub max_bytes: u64,
    pub part_size: u64,
    pub max_thumbnail: u64,
}

/// Takes a finished image that the caller uploaded for [`Place::Profile`] as their
/// picture. `people.removeAvatar` removes it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetAvatar {
    pub attachment: Id,
}
impl Command for SetAvatar {
    const NAME: &'static str = "attachments.setAvatar";
    type Output = ();
}

/// Takes an image uploaded for [`Place::Workspace`] as the logo, or removes it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetLogo {
    pub attachment: Option<Id>,
}
impl Command for SetLogo {
    const NAME: &'static str = "attachments.setLogo";
    type Output = ();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_as_many_parts_as_its_size_needs() {
        let sizes = [(0, 0), (1, 1), (PART, 1), (PART + 1, 2), (3 * PART, 3)];
        for (size, count) in sizes {
            assert_eq!(parts(size), count, "{size}");
        }
    }

    #[test]
    fn places_have_the_names_that_are_stored() {
        let json = |place: Place| serde_json::to_value(place).unwrap();
        assert_eq!(json(Place::Own), serde_json::json!({"kind": "own"}));
        assert_eq!(
            json(Place::Channel(Id::new("c1").unwrap())),
            serde_json::json!({"kind": "channel", "id": "c1"})
        );
    }
}
