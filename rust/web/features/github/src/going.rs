//! Comments that the server has and GitHub may still refuse. Nobody else has their words then, so
//! this browser keeps them until GitHub has them, also when their page is closed or loaded again.
use aulora_api::{Id, github::Kind};
use aulora_web_identity::Once;
use aulora_web_shell::{Draft, Shell};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

const SLOT: &str = "github.going";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Going {
    /// Names it here.
    pub id: Id,
    /// It is on its way to the server, which can have it already.
    #[serde(default)]
    pub once: Option<Once>,
    /// The server's name for it.
    #[serde(default)]
    pub sent: Option<Id>,
    pub repository: String,
    pub kind: Kind,
    pub number: u64,
    /// The ID of the GitHub account that it was written with.
    #[serde(default)]
    pub account: String,
    pub body: String,
    /// Why, once GitHub has refused it, or nobody knows any more.
    pub refused: Option<String>,
}

impl Going {
    pub fn is_about(&self, repository: &str, number: u64) -> bool {
        self.number == number && self.repository.eq_ignore_ascii_case(repository)
    }
}

/// Changes what is kept. Another tab can have changed it meanwhile, so it is read again each
/// time. False if the store doesn't take it, such as if it is too much. It can still be on its way to
/// the disk: see [`Storing`](aulora_web_shell::Storing).
///
/// `from` is a draft whose text goes there in the same step. If that doesn't work, nothing changes.
pub fn change(
    shell: Shell,
    all: RwSignal<Vec<Going>>,
    from: Option<Draft>,
    change: &dyn Fn(&mut Vec<Going>),
) -> bool {
    let user = shell.user().get_untracked();
    let stream = format!("user:{}", user.as_ref().map(Id::as_str).unwrap_or_default());
    let local = shell.local();
    let kept = local
        .as_ref()
        .and_then(|local| local.with(|store| store.draft(&stream, SLOT)).ok());
    let mut now = match &kept {
        Some(kept) => aulora_api::decode(kept.text.as_bytes()).unwrap_or_default(),
        // Nobody can read it now, such as after weeks without the server. Whoever asked says that it
        // wasn't sent, so it must not be in the list of this page either: that leaves later.
        None if local.is_some() && from.is_some() => return false,
        // Without a store it lasts as long as the page.
        None => all.get_untracked(),
    };
    change(&mut now);
    // Without a store, nobody has more than this page.
    let mut is_kept = local.is_none() || kept.is_some();
    if let Some((local, kept)) = local.zip(kept) {
        let text = if now.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&now).unwrap_or_default()
        };
        if let Some(from) = from {
            if !from.moves(SLOT, &text) {
                return false;
            }
        } else if text != kept.text {
            let _ = local.with(|store| store.save_draft(&stream, SLOT, kept.revision, &text));
            let now = local.with(|store| store.draft(&stream, SLOT));
            is_kept = now.is_ok_and(|now| now.text == text);
        }
    }
    all.set(now);
    is_kept
}
