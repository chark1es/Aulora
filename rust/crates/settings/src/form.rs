//! What someone is changing and hasn't saved. It is held here and not in a view, so two
//! windows on one page show the same words, and a change by somebody else takes nothing away.

use std::collections::{BTreeMap, btree_map::Entry};

use aulora_api::Id;
use aulora_client_chat::merge::both;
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
    /// The number of [`Permissions`](aulora_api::access::Permissions). See
    /// [`parse_rights`](crate::parse_rights).
    Rights,
    /// What a role changes in a channel or category. See [`Grants`](crate::Grants).
    ForRole(Id),
    ForMember(Id),
    /// 0 is no limit. See [`parse_bytes`](crate::words::parse_bytes).
    Quota,
    LargestUpload,
    /// The value of one of the server's variables.
    Variable(String),
    /// How mail is sent, `smtp` or `resend`. Or who writes summaries, `openrouter` or `other`.
    Provider,
    Sender,
    Host,
    Port,
    /// `implicit`, `starttls` or `none`.
    Tls,
    Username,
    /// Where the service is that writes summaries.
    Address,
    Model,
    /// Of summaries. Empty is that of the call.
    Language,
    Style,
    /// For how many days a transcript is kept. 0 is for good.
    KeptDays,
    /// Where a bot may be, as IDs with spaces between them, or `*` for everywhere.
    Places,
    /// A file of a bot, by its path.
    File(String),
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
    /// What the page still showed when the server took a text of this field. For as long as it
    /// shows that, it is older than `base`.
    #[serde(skip)]
    pub old: Option<String>,
}

impl Draft {
    /// Whether the page doesn't show yet what was saved last.
    pub fn is_ahead(&self, now: Option<&String>) -> bool {
        self.old.is_some() && self.old.as_ref() == now
    }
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

    /// `going` says that a text of this field is on its way. Then the one from before is a change
    /// too, because the server is about to have another.
    pub fn write(
        &mut self,
        page: &Page,
        field: Field,
        now: Option<String>,
        text: String,
        going: bool,
    ) {
        let key = (page.clone(), field);
        let before = self.0.remove(&key);
        let ahead = before.as_ref().is_some_and(|d| d.is_ahead(now.as_ref()));
        // Back to what is there.
        if !going && !ahead && now.as_deref() == Some(text.as_str()) {
            return;
        }
        let (base, old) = match before {
            Some(draft) if !draft.saved => (draft.base, draft.old),
            // What was saved is the newest that anybody knows.
            Some(draft) => (Some(draft.text), draft.old),
            None => (now, None),
        };
        let draft = Draft {
            base,
            text,
            saved: false,
            old,
        };
        self.0.insert(key, draft);
    }

    pub fn rebase(&mut self, page: &Page, field: &Field, now: Option<String>) {
        if let Some(draft) = self.0.get_mut(&(page.clone(), field.clone())) {
            draft.base = now;
            draft.old = None;
        }
    }

    /// Back to what is there, and that is about to change.
    pub fn go_back(&mut self, page: &Page, field: &Field) {
        if let Some(draft) = self.0.get_mut(&(page.clone(), field.clone()))
            && let Some(base) = &draft.base
        {
            draft.text.clone_from(base);
            return;
        }
        self.forget(page, field);
    }

    pub fn forget(&mut self, page: &Page, field: &Field) {
        self.0.remove(&(page.clone(), field.clone()));
    }

    /// The server took this text. `now` is what the page shows.
    pub fn saved(&mut self, page: &Page, field: &Field, text: &str, now: Option<String>) {
        if let Some(draft) = self.0.get_mut(&(page.clone(), field.clone())) {
            // A stream can be faster than the answer.
            let is_old = now == draft.base || draft.is_ahead(now.as_ref());
            draft.old = now.filter(|now| is_old && now != text);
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

    /// It can come late, if the device couldn't read it at first. Then a text that was typed since
    /// stands beside it. Of a value, such as a number or a choice, the newer one counts.
    pub fn restore(&mut self, page: &Page, kept: &str) {
        let kept: Vec<(Field, Draft)> = serde_json::from_str(kept).unwrap_or_default();
        for (field, draft) in kept {
            match self.0.entry((page.clone(), field)) {
                Entry::Vacant(place) => {
                    place.insert(draft);
                }
                Entry::Occupied(mut place) => {
                    let is_text = place.key().1.is_text();
                    let now = place.get_mut();
                    if now.saved && is_text {
                        // Nobody typed anything after that. If the server has another text than
                        // the one that this began from, both are shown.
                        *now = draft;
                    } else if is_text {
                        now.base = draft.base.or(now.base.take());
                        let base = now.base.as_deref().unwrap_or_default();
                        now.text = both(base, &now.text, &draft.text);
                    }
                }
            }
        }
    }
}

impl Field {
    /// Whether it is a text of any length, and not one value.
    fn is_text(&self) -> bool {
        matches!(
            self,
            Self::About | Self::Status | Self::Domains | Self::Style | Self::File(_)
        )
    }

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
