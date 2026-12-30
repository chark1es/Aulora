//! The pages of the PDFs that are open: how large each is, where its picture comes from, and what
//! it says. The rules are in `aulora-client-files`, and the server draws them.

use std::collections::BTreeMap;

use aulora_account::{Accounts, Do};
use aulora_api::{
    Failure, Id,
    files::{Action, GetPageText, GetPages, PageSource, PageText, Pages},
};
use aulora_api_client::sign_in::Request;
use aulora_client_files::pages::{self, Column};
use aulora_drive::refusal;
use serde::de::DeserializeOwned;

/// What a ticket is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Pages,
    Text(u32),
}

/// One version of one file.
#[derive(Debug)]
struct Paged {
    revision: i64,
    column: Option<Column>,
    texts: BTreeMap<u32, PageText>,
    asks: BTreeMap<u64, Asked>,
    problem: Option<String>,
}

impl Paged {
    fn new(revision: i64) -> Self {
        Self {
            revision,
            column: None,
            texts: BTreeMap::new(),
            asks: BTreeMap::new(),
            problem: None,
        }
    }

    fn waits_for(&self, asked: Asked) -> bool {
        self.asks.values().any(|own| *own == asked)
    }

    fn ask<Q: Action>(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        (question, asked): (&Q, Asked),
    ) -> Vec<Do> {
        let sent = accounts.call(account, Request::post(Q::PATH, question));
        let Some((ticket, dos)) = sent else {
            return vec![];
        };
        self.asks.insert(ticket, asked);
        dos
    }
}

fn read<T: DeserializeOwned>(answer: &Result<String, Failure>) -> Result<T, String> {
    let text = answer.as_ref().map_err(refusal)?;
    serde_json::from_str(text).map_err(|_| "The server sent something odd. Try again.".to_owned())
}

#[derive(Default)]
pub(super) struct Paging(BTreeMap<Id, Paged>);

impl Paging {
    pub fn column(&self, file: &Id) -> Option<&Column> {
        self.0.get(file)?.column.as_ref()
    }

    pub fn text(&self, file: &Id, page: u32) -> Option<&PageText> {
        self.0.get(file)?.texts.get(&page)
    }

    /// Why there are no pages.
    pub fn problem(&self, file: &Id) -> Option<&str> {
        self.0.get(file)?.problem.as_deref()
    }

    /// Whether these are the pages of this version.
    pub fn is_of(&self, file: &Id, revision: i64) -> bool {
        self.0.get(file).is_some_and(|own| own.revision == revision)
    }

    /// These PDFs are open now, each in this version. Nothing stays of any other.
    pub fn follow(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        open: Vec<(Id, i64)>,
        is_online: bool,
    ) -> Vec<Do> {
        self.0
            .retain(|file, _| open.iter().any(|(own, _)| own == file));
        let mut dos = vec![];
        for (file, revision) in open {
            let own = self.0.entry(file.clone());
            let own = own.or_insert_with(|| Paged::new(revision));
            if own.revision != revision {
                *own = Paged::new(revision);
            }
            if !is_online {
                // It can work once there is a connection again.
                own.problem = None;
                continue;
            }
            let is_done = own.column.is_some() || own.problem.is_some();
            if !is_done && !own.waits_for(Asked::Pages) {
                let question: GetPages = pages::ask(PageSource::File { file, revision });
                dos.extend(own.ask(accounts, account, (&question, Asked::Pages)));
            }
        }
        dos
    }

    /// Asks for a new address of the pictures, if the old one has ended or was `refused`.
    pub fn renew(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        (file, refused): (&Id, bool),
        now: i64,
    ) -> Vec<Do> {
        let Some(own) = self.0.get_mut(file) else {
            return vec![];
        };
        let question = own.column.as_mut().and_then(|all| all.renew(refused, now));
        match question {
            Some(question) => own.ask(accounts, account, (&question, Asked::Pages)),
            None => vec![],
        }
    }

    /// Asks what a page says, for whoever listens to it.
    pub fn read(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        (file, page): (&Id, u32),
    ) -> Vec<Do> {
        let Some(own) = self.0.get_mut(file) else {
            return vec![];
        };
        if own.texts.contains_key(&page) || own.waits_for(Asked::Text(page)) {
            return vec![];
        }
        let Some(question) = own.column.as_ref().map(|all| all.text(page)) else {
            return vec![];
        };
        let question: GetPageText = question;
        own.ask(accounts, account, (&question, Asked::Text(page)))
    }

    /// An answer, if one of these waits for it. Returns the file whose pages can have a new
    /// address now.
    pub fn answered(
        &mut self,
        ticket: u64,
        answer: &Result<String, Failure>,
        is_online: bool,
        now: i64,
    ) -> Option<Id> {
        let mut all = self.0.iter_mut();
        let (file, own, asked) =
            all.find_map(|(file, own)| own.asks.remove(&ticket).map(|asked| (file, own, asked)))?;
        match asked {
            Asked::Text(page) => {
                // Without it, only the number of the page is said.
                if let Ok(text) = read::<PageText>(answer) {
                    own.texts.insert(page, pages::without_places(text));
                }
                return None;
            }
            Asked::Pages => {}
        }
        let found = read::<Pages>(answer);
        match (&mut own.column, found) {
            (Some(column), found) => column.renewed(found.ok(), now),
            (column, Ok(found)) => {
                let of = PageSource::File {
                    file: file.clone(),
                    revision: own.revision,
                };
                *column = Some(Column::new(of, found, now));
            }
            (None, Err(why)) if is_online => own.problem = Some(why),
            (None, Err(_)) => {}
        }
        Some(file.clone())
    }
}
