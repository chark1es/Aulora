//! What can be scripted to go wrong, on the n-th call of a kind.

use crate::common::runner;
use aulora_drive_sync::DriveError;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Metadata,
    Head,
    Download,
    List,
    StartToken,
    Changes,
    StartUpload,
    /// A chunk before the last.
    Chunk,
    /// The chunk that ends the upload.
    Final,
    Status,
    /// `revisions.get`.
    Revision,
    /// `revisions.update`.
    Pin,
    /// `revisions.get?alt=media`.
    Media,
    About,
    GenerateId,
    StartCreate,
    /// Bytes of a create.
    Create,
    Rename,
    Permissions,
    /// `permissions.create`.
    Give,
    /// `permissions.delete`.
    Take,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Before,
    After,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    NotFound,
    RateLimited,
    Server,
    Transport,
    Timeout,
    Unreadable,
    PageExpired,
    Denied,
    Refused,
    /// Nothing left: the adapter had waited for too long.
    Unsent,
}

impl From<Failure> for DriveError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::NotFound => Self::NotFound,
            Failure::RateLimited => Self::RateLimited,
            Failure::Server => Self::Server,
            Failure::Transport => Self::Transport,
            Failure::Timeout => Self::Timeout,
            Failure::Unreadable => Self::Unreadable,
            Failure::PageExpired => Self::PageExpired,
            Failure::Denied => Self::Denied,
            Failure::Refused => Self::Refused(400),
            Failure::Unsent => Self::Unsent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    /// The request fails and nothing happens.
    Fail(Failure),
    /// The request takes effect and the reply is lost.
    Lose(Failure),
    /// The sender times out, and the bytes take effect later (A6).
    Late {
        ms: i64,
    },
    /// Every byte is held and nothing commits: 308 with a full `Range`.
    Hold,
    /// Only this many bytes of the chunk arrive: 308.
    Accept(u64),
    /// 200 with no body (A5).
    NoBody,
    /// A head read answers with the state from this many writes ago.
    Stale(usize),
    /// A download has other bytes of the same length, or fewer.
    Garble,
    Truncate,
    /// A 2xx whose body does not describe the upload (A4, K2).
    Body(Lie),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lie {
    OtherFile,
    /// Names the head the upload displaced.
    OldHead,
    OtherBytes,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Fault {
    pub kind: Kind,
    /// Calls of this kind to let through first.
    pub skip: u32,
    pub effect: Effect,
}

impl super::Fake {
    pub fn fault(&self, kind: Kind, skip: u32, effect: Effect) {
        self.state().faults.push(Fault { kind, skip, effect });
    }

    /// The fault for this call, if one is due. Calls are counted either way.
    pub(super) fn due(&self, kind: Kind) -> Option<Effect> {
        let effect = self.next(kind);
        runner::tell(|| match effect {
            Some(effect) => format!("    {kind:?}, {effect:?}"),
            None => format!("    {kind:?}"),
        });
        effect
    }

    fn next(&self, kind: Kind) -> Option<Effect> {
        let mut state = self.state();
        *state.calls.entry(format!("{kind:?}")).or_default() += 1;
        let at = state.faults.iter().position(|f| f.kind == kind)?;
        if state.faults[at].skip > 0 {
            state.faults[at].skip -= 1;
            return None;
        }
        Some(state.faults.remove(at).effect)
    }

    pub fn calls(&self, kind: Kind) -> u32 {
        self.state()
            .calls
            .get(&format!("{kind:?}"))
            .copied()
            .unwrap_or(0)
    }
}
