//! With which GitHub account somebody has begun each comment. Everybody sees who has written one, so
//! it goes out under another account only after a question.

use std::collections::BTreeMap;

use crate::{
    Ctx,
    cabinet::{Came, Job},
};

/// The IDs of the accounts, by the names of the drafts. It is no draft itself: nobody has written it.
pub(crate) const SLOT: &str = "connections.authors";

#[derive(Default)]
pub(crate) struct Authors {
    all: BTreeMap<String, String>,
    /// The device has said what it has. Before that nothing takes its place.
    is_read: bool,
}

impl Authors {
    pub fn begin(ctx: &mut Ctx<'_>) {
        ctx.step.jobs.push(Job::read(SLOT));
    }

    /// Nothing if nobody knows, such as if none was connected when they began.
    pub fn of(&self, draft: &str) -> Option<&str> {
        self.all.get(draft).map(String::as_str)
    }

    /// Somebody writes there. The account from when they began stays.
    pub fn begun(&mut self, ctx: &mut Ctx<'_>, draft: &str, account: &str) {
        if !self.all.contains_key(draft) {
            self.all.insert(draft.to_owned(), account.to_owned());
            self.keep(ctx);
        }
    }

    /// Only these drafts still have something, or nobody has read them yet.
    pub fn retain(&mut self, ctx: &mut Ctx<'_>, has: impl Fn(&str) -> bool) {
        let count = self.all.len();
        self.all.retain(|draft, _| has(draft));
        if self.all.len() != count {
            self.keep(ctx);
        }
    }

    pub fn came(&mut self, ctx: &mut Ctx<'_>, came: &Came) {
        match came {
            Came::Found(text) if !self.is_read => {
                self.is_read = true;
                let is_new = !self.all.is_empty();
                // What was there before stands first in the draft too.
                let before: BTreeMap<String, String> =
                    serde_json::from_str(text).unwrap_or_default();
                self.all.extend(before);
                if is_new {
                    self.keep(ctx);
                }
            }
            Came::Unread { damaged: true } if !self.is_read => {
                ctx.step.jobs.push(Job::give_up(SLOT));
            }
            _ => {}
        }
    }

    fn keep(&self, ctx: &mut Ctx<'_>) {
        if !self.is_read {
            return;
        }
        let text = if self.all.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&self.all).unwrap_or_default()
        };
        ctx.step.jobs.push(Job::write(SLOT, text));
    }
}
