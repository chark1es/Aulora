//! Reading and editing Google Docs where they are, in Drive.
//!
//! A person works with their own connection on what they picked. A client gets the same
//! model as for a Word file and sends the same edits. Here they become requests of the
//! Docs API, made to the revision that the person saw: if others have written since, Google
//! puts both together, and the server reads the result back and says what is different.
//!
//! **Once, as far as that can be told.** Google has no name for a request, so each edit
//! leaves a named range in the document, which nobody sees there and which is written in
//! the same step or not at all. After a lost answer that says whether the edit is in. The
//! README has the cases in which it can't be told.
mod doc;
mod fit;
mod journal;
mod plan;

use super::{
    act::{Act, author},
    edit::Refusal,
    engines::split,
    from_log,
    native::own,
};
use crate::{Caller, Error, Result, State, access as policy, limit};
use aulora_api::{
    Code, Id,
    documents::{Content, Edits, Word, WordEdit},
    files::{
        self as api, EditedGoogle, GoogleChange, GoogleContent, GoogleKind, GoogleTab, Review,
    },
};
use aulora_drive_sync::{Call, DriveError};
use aulora_google_drive::undone;
use doc::{Doc, Tab};
use journal::{Edit, Known};
use plan::{Plan, STEPS};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const READ_MS: i64 = 30_000;
const WRITE_MS: i64 = 60_000;
/// After this long a request that nobody heard of again isn't expected to arrive any more.
const LATE_MS: i64 = 2 * WRITE_MS;
/// How long parts of one reading are given out.
const VIEW_MS: i64 = 5 * 60 * 1000;
/// How long a revision is remembered as somebody saw it. Google takes edits to it for
/// several minutes, and a little longer if nobody writes.
const KEPT_MS: i64 = 30 * 60 * 1000;
/// Of all documents together, about.
const KEPT: usize = 64 * 1024 * 1024;
const TITLE: usize = 100;

/// The ranges that edits leave behind start like this.
const MARK: &str = "aulora-";

fn is_marker(name: &str) -> bool {
    name.starts_with(MARK)
}

/// One reading that is kept in memory.
pub(super) struct Kept {
    google: Id,
    revision: String,
    at: i64,
    weight: usize,
    doc: Arc<Doc>,
}

fn remembered(state: &State, google: &Id, revision: &str, age: i64) -> Option<Arc<Doc>> {
    let mut kept = super::hold(&state.files().docs);
    let now = state.now();
    kept.retain(|one| one.at > now - KEPT_MS);
    let mut found = kept.iter().rev();
    let found =
        found.find(|one| one.google == *google && one.revision == revision && one.at > now - age);
    found.map(|one| one.doc.clone())
}

fn remember(state: &State, google: &Id, revision: String, doc: Arc<Doc>) {
    let mut kept = super::hold(&state.files().docs);
    kept.retain(|one| one.google != *google || one.revision != revision);
    kept.push_back(Kept {
        google: google.clone(),
        revision,
        at: state.now(),
        weight: doc.tabs.iter().map(Tab::weight).sum(),
        doc,
    });
    while kept.len() > 1 && kept.iter().map(|one| one.weight).sum::<usize>() > KEPT {
        kept.pop_front();
    }
}

fn call(connection: &str, timeout_ms: i64) -> Call {
    Call {
        grant: connection.to_owned(),
        timeout_ms,
        shared_drive: None,
    }
}

fn unreached(e: DriveError) -> Error {
    match e {
        DriveError::Refused(403) => Error::new(
            Code::Denied,
            "In Google you may not do that with this document.",
        ),
        DriveError::Refused(_) => Error::invalid("Google didn't take that."),
        DriveError::RateLimited => Error::new(
            Code::Unavailable,
            "Google asks to slow down. Try again in a moment.",
        ),
        e => super::drive::from_sync(e.into()),
    }
}

fn refused(why: Refusal) -> Error {
    super::act::refused(why)
}

/// Each person has as many requests a minute as Google gives them.
async fn throttle(state: &State, caller: &Caller, what: &str) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let key = format!("files.google.{what}:{}", caller.user);
    limit::take(&mut db, state.now(), &key, 60, 60).await
}

/// The document as it is now, and the name of its revision.
async fn fetch(
    state: &State,
    google: &Id,
    connection: &str,
    drive_file: &str,
) -> Result<(String, Arc<Doc>)> {
    let adapter = super::drive::google(state).await?;
    let bytes = adapter.document(&call(connection, READ_MS), drive_file);
    let bytes = bytes.await.map_err(unreached)?;
    let read = tokio::task::spawn_blocking(move || {
        let doc = doc::read(&bytes)?;
        // Whoever may only read gets no revision from Google. This names what they saw.
        let revision = doc.revision.clone().unwrap_or_else(|| {
            let digest = Sha256::digest(&bytes);
            let digest: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
            format!("read-{digest}")
        });
        Ok::<_, Refusal>((revision, Arc::new(doc)))
    });
    let (revision, doc) = read.await.map_err(anyhow::Error::from)?.map_err(refused)?;
    remember(state, google, revision.clone(), doc.clone());
    Ok((revision, doc))
}

impl Act for api::ReadGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<GoogleContent> {
        let entry = own(state, caller, &self.google).await?;
        let connection = entry.connection()?;
        if entry.kind != GoogleKind::Document {
            return Err(Error::invalid("This isn't a Google Doc."));
        }
        let known = self.revision.as_deref();
        let known = known.and_then(|revision| {
            let doc = remembered(state, &entry.id, revision, VIEW_MS)?;
            Some((revision.to_owned(), doc))
        });
        let (revision, doc) = match known {
            Some(known) => known,
            None => {
                throttle(state, caller, "read").await?;
                fetch(state, &entry.id, connection, &entry.drive_file).await?
            }
        };
        let tab = match &self.tab {
            Some(id) => doc.tabs.iter().position(|tab| tab.id == *id),
            None => Some(0),
        };
        let tab = tab.ok_or_else(|| Error::invalid("The document has no such tab any more."))?;
        let tabs = doc.tabs.iter().map(|tab| GoogleTab {
            id: tab.id.clone(),
            title: tab.title.clone(),
            level: tab.level,
        });
        let (tabs, read) = (tabs.collect(), doc.clone());
        let parts = tokio::task::spawn_blocking(move || split(read.tabs[tab].blocks()));
        let mut parts = parts.await.map_err(anyhow::Error::from)?.map_err(refused)?;
        if self.part >= parts.len() {
            return Err(Error::invalid("There is no such part."));
        }
        let shown = &doc.tabs[tab];
        Ok(GoogleContent {
            revision,
            can_edit: doc.revision.is_some() && shown.exact,
            tabs,
            tab: shown.id.clone(),
            parts: parts.len(),
            content: Content::Word(Word {
                styles: match self.part {
                    0 => shown.styles.clone(),
                    _ => Vec::new(),
                },
                blocks: parts.swap_remove(self.part),
            }),
        })
    }
}

/// An edit as Google gets it, and what it should come to.
struct Prepared {
    requests: Vec<Value>,
    /// The tab that was written in, as it should read afterwards.
    expected: Option<Tab>,
}

const TAB: &str = "that tab isn't in the document";

fn title(text: &str) -> Result<&str, Refusal> {
    let text = text.trim();
    let fine = !text.is_empty() && text.chars().count() <= TITLE;
    match fine && !text.chars().any(char::is_control) {
        true => Ok(text),
        false => Err(Refusal::No("that can't be the name of a tab".into())),
    }
}

fn steps(edits: &Edits) -> Result<&[WordEdit], Refusal> {
    match edits {
        Edits::Word(steps) if steps.is_empty() => Err(Refusal::No("nothing was asked for".into())),
        Edits::Word(steps) if steps.len() > STEPS => {
            Err(Refusal::No("those are too many changes at once".into()))
        }
        Edits::Word(steps) => Ok(steps),
        _ => Err(Refusal::No("those aren't changes of a text".into())),
    }
}

/// The tab, if it is there and is still called what the person saw.
fn named<'a>(doc: &'a Doc, id: &str, seen: &str) -> Result<&'a Tab, Refusal> {
    let tab = doc.tabs.iter().find(|tab| tab.id == id);
    let tab = tab.ok_or(Refusal::Moved(TAB.into()))?;
    match tab.title == seen {
        true => Ok(tab),
        false => Err(Refusal::Moved("somebody renamed that tab".into())),
    }
}

fn prepare(doc: &Doc, change: &GoogleChange, mark: &str) -> Result<Prepared, Refusal> {
    // Those of earlier edits, wherever they are.
    let stale: Vec<String> = doc
        .tabs
        .iter()
        .flat_map(|tab| tab.marks.iter().map(|(_, id)| id.clone()))
        .collect();
    // Writes the marker into any tab but this one.
    let beside = |gone: Option<&str>| {
        let mut there = doc.tabs.iter().filter(|tab| tab.exact);
        let tab = there.find(|tab| Some(tab.id.as_str()) != gone);
        let mut tab = tab.ok_or(Refusal::No(TAB.into()))?.clone();
        let mut plan = Plan::new(&mut tab)?;
        plan.clear(&stale);
        plan.mark(mark)?;
        Ok::<_, Refusal>(plan.requests)
    };
    Ok(match change {
        GoogleChange::Edit { tab, edits } => {
            let mut tab = doc
                .tabs
                .iter()
                .find(|one| one.id == *tab)
                .ok_or(Refusal::Moved(TAB.into()))?
                .clone();
            let mut plan = Plan::new(&mut tab)?;
            plan.clear(&stale);
            for step in steps(edits)? {
                plan.step(step)?;
            }
            plan.mark(mark)?;
            let requests = plan.requests;
            Prepared {
                requests,
                expected: Some(tab),
            }
        }
        GoogleChange::AddTab { title: name, after } => {
            let mut made = json!({"title": title(name)?});
            match after {
                None => made["index"] = 0.into(),
                Some(id) => {
                    let tab = doc.tabs.iter().find(|tab| tab.id == *id);
                    let tab = tab.ok_or(Refusal::Moved(TAB.into()))?;
                    made["index"] = (tab.index + 1).into();
                    if let Some(parent) = &tab.parent {
                        made["parentTabId"] = parent.as_str().into();
                    }
                }
            }
            let mut requests = vec![json!({"addDocumentTab": {"tabProperties": made}})];
            requests.extend(beside(None)?);
            Prepared {
                requests,
                expected: None,
            }
        }
        GoogleChange::RenameTab {
            tab,
            seen,
            title: name,
        } => {
            let tab = named(doc, tab, seen)?;
            let properties = json!({"tabId": tab.id, "title": title(name)?});
            let request = json!({"tabProperties": properties, "fields": "title"});
            let mut requests = vec![json!({"updateDocumentTabProperties": request})];
            requests.extend(beside(None)?);
            Prepared {
                requests,
                expected: None,
            }
        }
        GoogleChange::RemoveTab { tab, seen } => {
            let tab = named(doc, tab, seen)?;
            let id = Some(tab.id.as_str());
            if doc.tabs.iter().any(|tab| tab.parent.as_deref() == id) {
                let why = "other tabs are inside this one, and would go with it";
                return Err(Refusal::No(why.into()));
            }
            if doc.tabs.len() == 1 {
                return Err(Refusal::No("a document has to keep one tab".into()));
            }
            // Its own markers go with it, and naming them then would be an error.
            let mut requests = beside(id)?;
            requests.push(json!({"deleteTab": {"tabId": tab.id}}));
            Prepared {
                requests,
                expected: None,
            }
        }
    })
}

/// The same change for a document that others have changed since.
fn refit(own: &Doc, theirs: &Doc, change: &GoogleChange) -> Result<GoogleChange, Refusal> {
    let GoogleChange::Edit { tab, edits } = change else {
        // These say what they saw, which is looked at again.
        return Ok(change.clone());
    };
    let find = |doc: &Doc| doc.tabs.iter().find(|one| one.id == *tab).cloned();
    let own = find(own).ok_or(Refusal::No(TAB.into()))?;
    let theirs = find(theirs).ok_or(Refusal::Moved("somebody removed that tab".into()))?;
    Ok(GoogleChange::Edit {
        tab: tab.clone(),
        edits: Edits::Word(fit::refit(&own, &theirs, steps(edits)?)?),
    })
}

fn has_mark(doc: &Doc, mark: &str) -> bool {
    let mut marks = doc.tabs.iter().flat_map(|tab| &tab.marks);
    marks.any(|(name, _)| name == mark)
}

/// One request to edit, on its way.
struct Trip<'a> {
    edit: Edit<'a>,
    connection: &'a str,
    drive_file: &'a str,
    mark: String,
}

enum Settled {
    Answer(EditedGoogle),
    /// It surely isn't in, and may be sent again.
    Again,
}

impl Trip<'_> {
    fn state(&self) -> &State {
        self.edit.state
    }

    async fn fetch(&self) -> Result<(String, Arc<Doc>)> {
        fetch(
            self.state(),
            self.edit.google,
            self.connection,
            self.drive_file,
        )
        .await
    }

    /// It is in the document. Reads that back and says what is different.
    async fn landed(
        &self,
        revision: Option<String>,
        expected: Option<&Tab>,
    ) -> Result<EditedGoogle> {
        let found = self.fetch().await.ok();
        let (mut merged, mut checked, mut review) = (false, false, Vec::<Review>::new());
        if let (Some((_, doc)), Some(expected)) = (&found, expected) {
            match doc.tabs.iter().find(|tab| tab.id == expected.id) {
                Some(now) => {
                    (merged, review) = fit::review(expected, now);
                    checked = true;
                }
                // Somebody removed the tab in the same moment.
                None => merged = true,
            }
        }
        let revision = found.map(|(revision, _)| revision).or(revision);
        let answer = EditedGoogle::Saved {
            revision,
            merged,
            checked,
            review,
        };
        self.edit.done(answer).await
    }

    /// An earlier try got no answer. The document says whether it is in.
    async fn settle(&self, base: &str, at: i64, expected: Option<&Tab>) -> Result<Settled> {
        let (revision, doc) = self.fetch().await?;
        if has_mark(&doc, &self.mark) {
            let answer = self.landed(Some(revision), expected).await?;
            return Ok(Settled::Answer(answer));
        }
        if self.state().now() < at + LATE_MS {
            return Err(Error::new(
                Code::Unavailable,
                "Google hasn't said yet whether this change arrived. Ask again in a moment.",
            ));
        }
        if revision == base {
            return Ok(Settled::Again);
        }
        // Somebody wrote since. They can have removed what the marker was on.
        let answer = EditedGoogle::Unsure { revision };
        Ok(Settled::Answer(self.edit.done(answer).await?))
    }
}

fn moved(revision: String, why: impl std::fmt::Display) -> EditedGoogle {
    EditedGoogle::Moved {
        revision,
        why: format!("That doesn't fit any more: {why}."),
    }
}

impl Act for api::EditGoogle {
    async fn act(self, state: &State, caller: &Caller) -> Result<EditedGoogle> {
        let actor = author(state, caller, &self.once)?;
        throttle(state, caller, "edit").await?;
        {
            // Not in a timeout.
            let mut db = state.pool().acquire().await?;
            policy::member(&mut db, &caller.user, true, state.now()).await?;
        }
        let entry = own(state, caller, &self.google).await?;
        let connection = entry.connection()?;
        if entry.kind != GoogleKind::Document {
            return Err(Error::invalid("This isn't a Google Doc."));
        }
        let digests = super::log(state).await?.digests();
        let asked = serde_json::to_vec(&(&self.revision, &self.change))?;
        let mark = digests.tag("google-mark", self.once.save.as_str().as_bytes());
        let mark: String = mark[..12].iter().map(|b| format!("{b:02x}")).collect();
        let trip = Trip {
            edit: Edit {
                state,
                google: &entry.id,
                save: &self.once.save,
                digest: digests.tag("google-edit", &asked),
            },
            connection,
            drive_file: &entry.drive_file,
            mark: format!("{MARK}{}-{mark}", entry.id),
        };
        // One after another, so that a repeat finds what the first one came to.
        let _turn = state.files().turn(format!("google:{}", entry.id)).await?;
        let mut before = None;
        match trip.edit.known().await? {
            Known::Done(answer) => return Ok(answer),
            Known::New if actor.epoch != self.once.epoch => {
                return Err(from_log(aulora_files::Error::Expired));
            }
            Known::New => {}
            Known::Sent { base, at } => match trip.settle(&base, at, None).await? {
                Settled::Answer(answer) => return Ok(answer),
                Settled::Again => before = Some(at),
            },
        }
        let seen = remembered(state, &entry.id, &self.revision, KEPT_MS);
        let (mut revision, mut doc) = match seen {
            Some(doc) => (self.revision.clone(), doc),
            None => trip.fetch().await?,
        };
        if revision != self.revision {
            // What they saw is gone, so nobody can say where their places are now.
            return Ok(moved(
                revision,
                "the document has changed since you opened it",
            ));
        }
        if doc.revision.is_none() {
            return Err(Error::denied());
        }
        let mut change = self.change;
        for last in [false, true] {
            if has_mark(&doc, &trip.mark) {
                // From before this server forgot it, such as before a restore.
                if trip.edit.send(&revision, before, state.now()).await? {
                    return trip.landed(Some(revision), None).await;
                }
            }
            let made = {
                let (doc, change, mark) = (doc.clone(), change.clone(), trip.mark.clone());
                tokio::task::spawn_blocking(move || prepare(&doc, &change, &mark)).await
            };
            let prepared = match made.map_err(anyhow::Error::from)? {
                Ok(prepared) => prepared,
                Err(Refusal::Moved(why)) => return Ok(moved(revision, why)),
                Err(why) => return Err(refused(why)),
            };
            let at = state.now();
            if !trip.edit.send(&revision, before, at).await? {
                return Err(Error::new(
                    Code::Unavailable,
                    "This change is on its way already. Ask again in a moment.",
                ));
            }
            let body = json!({
                "requests": prepared.requests,
                "writeControl": {"targetRevisionId": revision},
            });
            let adapter = super::drive::google(state).await?;
            let call = call(connection, WRITE_MS);
            let sent = adapter.change_document(&call, &entry.drive_file, &body);
            let e = match sent.await {
                Ok(revision) => return trip.landed(revision, prepared.expected.as_ref()).await,
                Err(e) => e,
            };
            if !undone(e) {
                let settled = trip
                    .settle(&revision, at, prepared.expected.as_ref())
                    .await?;
                return match settled {
                    Settled::Answer(answer) => Ok(answer),
                    Settled::Again => Err(unreached(DriveError::Server)),
                };
            }
            trip.edit.forget().await?;
            before = None;
            if e != DriveError::Refused(400) {
                return Err(unreached(e));
            }
            // Google says the same to a revision that is too old and to a request that it
            // doesn't like. The document tells them apart.
            let (now, theirs) = trip.fetch().await?;
            if now == revision {
                return Err(unreached(e));
            }
            if last {
                return Ok(moved(now, "others are writing there right now"));
            }
            let fitted = {
                let (own, theirs, change) = (doc.clone(), theirs.clone(), change.clone());
                tokio::task::spawn_blocking(move || refit(&own, &theirs, &change)).await
            };
            change = match fitted.map_err(anyhow::Error::from)? {
                Ok(change) => change,
                Err(Refusal::Moved(why)) => return Ok(moved(now, why)),
                Err(why) => return Err(refused(why)),
            };
            (revision, doc) = (now, theirs);
        }
        Ok(moved(revision, "others are writing there right now"))
    }
}
