//! What someone is changing and hasn't saved. It is held here and not in a view, so two
//! windows on one page show the same words, and a change by somebody else takes nothing away.

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    access::{Override, Permissions, Target},
};
use serde::{Deserialize, Serialize};

use crate::Page;

/// One thing that can be changed on a page. Its value is always a text. Nothing secret is
/// ever here.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    Name,
    /// About oneself, or about the workspace, a channel or a bot.
    About,
    Status,
    /// When the status goes, in Unix milliseconds. Empty if it stays.
    StatusUntil,
    /// Email domains, with spaces or commas between them.
    Domains,
    CallLimit,
    /// How long the audit log is kept. 0 is forever, and empty is undecided.
    AuditDays,
    /// `#rrggbb`, or empty.
    Color,
    /// [`Permissions`] as a number. See [`parse_rights`].
    Rights,
    /// What a role changes in a channel or category. See [`Grants`].
    ForRole(Id),
    ForMember(Id),
    /// 0 is no limit. See [`parse_bytes`](crate::words::parse_bytes).
    Quota,
    LargestUpload,
    /// The value of one of the server's variables.
    Variable(String),
    /// `smtp` or `resend`.
    Provider,
    Sender,
    Host,
    Port,
    /// `implicit`, `starttls` or `none`.
    Tls,
    Username,
    /// Where a bot may be, as IDs with spaces between them, or `*` for everywhere.
    Places,
    /// A file of a bot, by its path.
    File(String),
}

/// What an override allows and refuses. Everything else is as elsewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Grants {
    pub allow: Permissions,
    pub deny: Permissions,
}

impl Grants {
    pub fn text(self) -> String {
        if self == Self::default() {
            return String::new();
        }
        format!("{} {}", self.allow.bits(), self.deny.bits())
    }

    /// An empty text changes nothing.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return Some(Self::default());
        }
        let (allow, deny) = text.split_once(' ')?;
        Some(Self {
            allow: parse_rights(allow)?,
            deny: parse_rights(deny)?,
        })
    }

    pub(crate) fn of(overrides: &[Override], target: &Target) -> Self {
        let own = overrides.iter().find(|one| one.target == *target);
        own.map_or_else(Self::default, |one| Self {
            allow: one.allow,
            deny: one.deny,
        })
    }
}

pub fn parse_rights(text: &str) -> Option<Permissions> {
    text.parse().ok().map(Permissions::from_bits)
}

/// What is there `now`, with everything that this person changed from `before` to `mine`. So
/// two people can change different rights at the same time.
pub(crate) fn merge(before: Grants, mine: Grants, now: Grants) -> Grants {
    let differ = |a: Permissions, b: Permissions| a.without(b).with(b.without(a));
    let changed = differ(before.allow, mine.allow).with(differ(before.deny, mine.deny));
    let one = |mine: Permissions, now: Permissions| now.without(changed).with(mine.both(changed));
    Grants {
        allow: one(mine.allow, now.allow),
        deny: one(mine.deny, now.deny),
    }
}

/// Words that someone typed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Draft {
    /// What was there when they began. Nothing if there was nothing, such as a new file.
    pub base: Option<String>,
    pub text: String,
    /// The server has it. What it says next takes the place of this.
    #[serde(skip)]
    pub saved: bool,
}

/// Words that nobody saved and nobody can save any more. Offer them for copying, once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rescued {
    pub page: Page,
    pub field: Field,
    pub text: String,
}

#[derive(Default)]
pub(crate) struct Drafts(BTreeMap<(Page, Field), Draft>);

impl Drafts {
    pub fn get(&self, page: &Page, field: &Field) -> Option<&Draft> {
        self.0.get(&(page.clone(), field.clone()))
    }

    pub fn of(&self, page: &Page) -> impl Iterator<Item = (&Field, &Draft)> {
        let own = self.0.iter().filter(move |((of, _), _)| of == page);
        own.map(|((_, field), draft)| (field, draft))
    }

    pub fn pages(&self) -> Vec<Page> {
        let mut pages: Vec<Page> = self.0.keys().map(|(page, _)| page.clone()).collect();
        pages.dedup();
        pages
    }

    pub fn write(&mut self, page: &Page, field: Field, now: Option<String>, text: String) {
        let key = (page.clone(), field);
        let base = match self.0.remove(&key) {
            Some(draft) if !draft.saved => draft.base,
            // What was saved is the newest that anybody knows.
            Some(draft) => Some(draft.text),
            None => now.clone(),
        };
        // Back to what is there.
        if now.as_deref() == Some(text.as_str()) {
            return;
        }
        let draft = Draft {
            base,
            text,
            saved: false,
        };
        self.0.insert(key, draft);
    }

    pub fn rebase(&mut self, page: &Page, field: &Field, now: Option<String>) {
        if let Some(draft) = self.0.get_mut(&(page.clone(), field.clone())) {
            draft.base = now;
        }
    }

    pub fn forget(&mut self, page: &Page, field: &Field) {
        self.0.remove(&(page.clone(), field.clone()));
    }

    /// The server took this text.
    pub fn saved(&mut self, page: &Page, field: &Field, text: &str) {
        if let Some(draft) = self.0.get_mut(&(page.clone(), field.clone())) {
            if draft.text == text {
                draft.saved = true;
            } else {
                // Someone went on typing.
                draft.base = Some(text.to_owned());
            }
        }
    }

    /// The server has said again what is in these fields.
    pub fn renew(&mut self, page: &Page, which: impl Fn(&Field) -> bool) {
        self.0
            .retain(|(of, field), draft| !(draft.saved && of == page && which(field)));
    }

    pub fn is_empty(&self, page: &Page) -> bool {
        self.of(page).all(|(_, draft)| draft.saved)
    }

    /// Nothing of these pages stays.
    pub fn rescue(&mut self, gone: impl Fn(&Page) -> bool) -> Vec<Rescued> {
        let all = std::mem::take(&mut self.0);
        let mut rescued = vec![];
        for ((page, field), draft) in all {
            if !gone(&page) {
                self.0.insert((page, field), draft);
            } else if !draft.saved && field.is_words() {
                let text = draft.text;
                rescued.push(Rescued { page, field, text });
            }
        }
        rescued
    }

    pub fn keep(&self, page: &Page) -> Option<String> {
        let own = self.of(page).filter(|(_, draft)| !draft.saved);
        let own: Vec<_> = own.collect();
        if own.is_empty() {
            return None;
        }
        serde_json::to_string(&own).ok()
    }

    /// Nothing that was typed since is replaced.
    pub fn restore(&mut self, page: &Page, kept: &str) {
        let kept: Vec<(Field, Draft)> = serde_json::from_str(kept).unwrap_or_default();
        for (field, draft) in kept {
            self.0.entry((page.clone(), field)).or_insert(draft);
        }
    }
}

impl Field {
    /// Whether a person can do something with the text itself.
    pub(crate) fn is_words(&self) -> bool {
        let numbers = [
            Self::StatusUntil,
            Self::Rights,
            Self::Places,
            Self::Provider,
            Self::Tls,
        ];
        !numbers.contains(self) && !matches!(self, Self::ForRole(_) | Self::ForMember(_))
    }
}

/// The words in what [`Settings::keep`](crate::Settings::keep) returned, for someone to copy.
pub fn words_in(kept: &str) -> Vec<String> {
    let kept: Vec<(Field, Draft)> = serde_json::from_str(kept).unwrap_or_default();
    let words = kept.into_iter().filter(|(field, _)| field.is_words());
    words.map(|(_, draft)| draft.text).collect()
}
