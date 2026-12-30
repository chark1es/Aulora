//! Google Docs: reading one, and an edit from its plan to the look at the result.
use super::{
    KEPT, KEPT_MS, MARK, READ_MS, Trip, VIEW_MS, WRITE_MS, call, doc,
    doc::{Doc, Tab},
    expired, fit,
    journal::Known,
    on_its_way,
    plan::{Plan, STEPS},
    refused, throttle, unknown, unreached,
};
use crate::{
    Caller, Error, Result, State,
    files::{edit::Refusal, engines::split, native::Entry},
};
use aulora_api::{
    Id,
    documents::{Content, Edits, Word, WordEdit},
    files::{EditedGoogle, GoogleChange, GoogleContent, GoogleTab, ReadGoogle, Review},
};
use aulora_drive_sync::DriveError;
use aulora_google_drive::undone;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// After this long a request that nobody heard of again isn't expected to arrive any more.
const LATE_MS: i64 = 2 * WRITE_MS;
const TITLE: usize = 100;

pub(super) fn is_marker(name: &str) -> bool {
    name.starts_with(MARK)
}

/// One reading that is kept in memory.
pub(in crate::files) struct Kept {
    google: Id,
    revision: String,
    at: i64,
    weight: usize,
    doc: Arc<Doc>,
}

fn remembered(state: &State, google: &Id, revision: &str, age: i64) -> Option<Arc<Doc>> {
    let mut kept = crate::files::hold(&state.files().docs);
    let now = state.now();
    kept.retain(|one| one.at > now - KEPT_MS);
    let mut found = kept.iter().rev();
    let found =
        found.find(|one| one.google == *google && one.revision == revision && one.at > now - age);
    found.map(|one| one.doc.clone())
}

fn remember(state: &State, google: &Id, revision: String, doc: Arc<Doc>) {
    let mut kept = crate::files::hold(&state.files().docs);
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

/// The document as it is now, and the name of its revision.
async fn fetch(
    state: &State,
    google: &Id,
    connection: &str,
    drive_file: &str,
) -> Result<(String, Arc<Doc>)> {
    let adapter = crate::files::drive::google(state).await?;
    let call = call(connection, READ_MS);
    let bytes = adapter.document(&call, drive_file).await;
    let bytes = bytes.map_err(unreached)?;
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

pub(super) async fn read(
    state: &State,
    caller: &Caller,
    entry: &Entry,
    asked: &ReadGoogle,
) -> Result<GoogleContent> {
    let connection = entry.connection()?;
    let known = asked.revision.as_deref();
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
    let tab = match &asked.tab {
        Some(id) => doc.tabs.iter().position(|tab| tab.id == *id),
        None => Some(0),
    };
    let tab = tab.ok_or_else(|| Error::invalid("The document has no such tab any more."))?;
    let tabs = doc.tabs.iter().map(|tab| GoogleTab {
        id: tab.id.clone(),
        title: tab.title.clone(),
        level: tab.level,
        size: None,
    });
    let (tabs, read) = (tabs.collect(), doc.clone());
    let parts = tokio::task::spawn_blocking(move || split(read.tabs[tab].blocks()));
    let mut parts = parts.await.map_err(anyhow::Error::from)?.map_err(refused)?;
    if asked.part >= parts.len() {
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
            styles: match asked.part {
                0 => shown.styles.clone(),
                _ => Vec::new(),
            },
            blocks: parts.swap_remove(asked.part),
        }),
    })
}

/// An edit as Google gets it, and what it should come to.
struct Prepared {
    requests: Vec<Value>,
    /// The tab that was written in, as it should read afterwards.
    expected: Option<Tab>,
    /// It removes something or puts something else in its place, such as a link or a look, so it
    /// may only be made to the very revision that it names. Google would put it together with
    /// what others have just done there, and theirs would be gone without a word.
    replaces: bool,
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

/// `done` are the names of earlier edits that nobody needs any more. Any other name there is not
/// this server's to take away, whatever it looks like.
fn prepare(
    doc: &Doc,
    change: &GoogleChange,
    mark: &str,
    done: &[String],
) -> Result<Prepared, Refusal> {
    // Wherever they are.
    let marks = doc.tabs.iter().flat_map(|tab| &tab.marks);
    let stale = marks.filter(|(name, _)| done.contains(name));
    let stale: Vec<String> = stale.map(|(_, id)| id.clone()).collect();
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
                .find(|one| Some(&one.id) == tab.as_ref())
                .ok_or(Refusal::Moved(TAB.into()))?
                .clone();
            let mut plan = Plan::new(&mut tab)?;
            plan.clear(&stale);
            let steps = steps(edits)?;
            for step in steps {
                plan.step(step)?;
            }
            plan.mark(mark)?;
            let requests = plan.requests;
            // Google puts these together with what others write, and the look at the result says
            // if a paragraph reads differently than it should.
            let adds = |step: &WordEdit| {
                // Letters that are typed over go, with their look and their link.
                matches!(step, WordEdit::Type { start, end, .. } if start == end)
                    || matches!(
                        step,
                        WordEdit::SplitParagraph { .. }
                            | WordEdit::InsertTable { .. }
                            | WordEdit::InsertRow { .. }
                            | WordEdit::InsertColumn { .. }
                    )
            };
            Prepared {
                requests,
                expected: Some(tab),
                replaces: !steps.iter().all(adds),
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
                replaces: false,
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
                replaces: false,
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
                replaces: true,
            }
        }
    })
}

/// The same change for a document that others have changed since.
fn refit(own: &Doc, theirs: &Doc, change: &GoogleChange) -> Result<GoogleChange, Refusal> {
    let find = |doc: &Doc, id: Option<&String>| {
        let mut tabs = doc.tabs.iter();
        tabs.find(|one| Some(&one.id) == id).cloned()
    };
    let gone = || Refusal::Moved("somebody removed that tab".into());
    let (tab, edits) = match change {
        GoogleChange::Edit { tab, edits } => (tab, edits),
        GoogleChange::RemoveTab { tab, .. } => {
            let own = find(own, Some(tab)).ok_or(Refusal::No(TAB.into()))?;
            let theirs = find(theirs, Some(tab)).ok_or_else(gone)?;
            return match own.whole == theirs.whole {
                true => Ok(change.clone()),
                false => Err(Refusal::Moved(fit::LOST.into())),
            };
        }
        // These say what they saw, which is looked at again.
        GoogleChange::AddTab { .. } | GoogleChange::RenameTab { .. } => return Ok(change.clone()),
    };
    let own = find(own, tab.as_ref()).ok_or(Refusal::No(TAB.into()))?;
    let theirs = find(theirs, tab.as_ref()).ok_or_else(gone)?;
    Ok(GoogleChange::Edit {
        tab: tab.clone(),
        edits: Edits::Word(fit::refit(&own, &theirs, steps(edits)?)?),
    })
}

fn has_mark(doc: &Doc, mark: &str) -> bool {
    let mut marks = doc.tabs.iter().flat_map(|tab| &tab.marks);
    marks.any(|(name, _)| name == mark)
}

enum Settled {
    Answer(EditedGoogle),
    /// It surely isn't in, and may be sent again.
    Again,
}

impl Trip<'_> {
    async fn fetch(&self) -> Result<(String, Arc<Doc>)> {
        fetch(
            self.edit.state,
            self.edit.google,
            self.connection,
            self.drive_file,
        )
        .await
    }

    /// It is in the document. Reads that back and says what is different. `others` says that it
    /// was fitted into what somebody else had written, and `sole` that Google made it to nothing but
    /// the revision that it was planned on, and gave `revision` as the one after it.
    async fn landed(
        &self,
        revision: Option<String>,
        expected: Option<&Tab>,
        others: bool,
        sole: bool,
    ) -> Result<EditedGoogle> {
        let found = self.fetch().await.ok();
        let sole = sole && found.as_ref().map(|(after, _)| after) == revision.as_ref();
        let (mut merged, mut checked, mut review) = (false, false, Vec::<Review>::new());
        if let (Some((_, doc)), Some(expected)) = (&found, expected) {
            match doc.tabs.iter().find(|tab| tab.id == expected.id) {
                Some(now) => {
                    (merged, review) = fit::review(expected, now);
                    // The next edit starts from here, and could replace a look that somebody has just
                    // given to it and that this person hasn't seen.
                    merged |= !merged && !sole && expected.is_redressed(now);
                    checked = true;
                }
                // Somebody removed the tab in the same moment.
                None => merged = true,
            }
        }
        let revision = found.map(|(revision, _)| revision).or(revision);
        let answer = EditedGoogle::Saved {
            revision,
            merged: merged || others,
            checked,
            review,
        };
        self.edit.done(answer).await
    }

    /// An earlier try got no answer. The document says whether it is in.
    async fn settle(
        &self,
        base: &str,
        at: i64,
        expected: Option<&Tab>,
        others: bool,
    ) -> Result<Settled> {
        let (revision, doc) = self.fetch().await?;
        if has_mark(&doc, &self.mark) {
            let answer = self.landed(Some(revision), expected, others, false).await?;
            return Ok(Settled::Answer(answer));
        }
        if self.edit.state.now() < at + LATE_MS {
            return Err(unknown());
        }
        if revision == base {
            return Ok(Settled::Again);
        }
        // Somebody wrote since. They can have removed what the marker was on.
        let answer = EditedGoogle::Unsure { revision };
        Ok(Settled::Answer(self.edit.done(answer).await?))
    }

    /// From what the person saw to what came of it.
    pub async fn edit_doc(
        &self,
        fresh: bool,
        revision: Option<&str>,
        mut change: GoogleChange,
    ) -> Result<EditedGoogle> {
        let state = self.edit.state;
        let mut before = None;
        match self.edit.known().await? {
            Known::Done(answer) => return Ok(answer),
            Known::New if !fresh => {
                return Err(expired());
            }
            Known::New => {}
            Known::Sent { base, at } => match self.settle(&base, at, None, false).await? {
                Settled::Answer(answer) => return Ok(answer),
                Settled::Again => before = Some(at),
            },
        }
        let asked = revision.ok_or_else(|| Error::invalid("Say which revision you saw."))?;
        let seen = remembered(state, self.edit.google, asked, KEPT_MS);
        let (mut revision, mut doc) = match seen {
            Some(doc) => (asked.to_owned(), doc),
            None => self.fetch().await?,
        };
        if revision != asked {
            // What they saw is gone, so nobody can say where their places are now.
            return Ok(moved(
                revision,
                "the document has changed since you opened it",
            ));
        }
        if doc.revision.is_none() {
            return Err(Error::denied());
        }
        for last in [false, true] {
            if has_mark(&doc, &self.mark) {
                // From before this server forgot it, such as before a restore.
                if self.edit.send(&revision, before, state.now()).await? {
                    return self.landed(Some(revision), None, false, false).await;
                }
            }
            let made = {
                let (doc, change, mark) = (doc.clone(), change.clone(), self.mark.clone());
                let done = self.edit.done_marks().await?;
                let made = move || prepare(&doc, &change, &mark, &done);
                tokio::task::spawn_blocking(made).await
            };
            let prepared = match made.map_err(anyhow::Error::from)? {
                Ok(prepared) => prepared,
                Err(Refusal::Moved(why)) => return Ok(moved(revision, why)),
                Err(why) => return Err(refused(why)),
            };
            let at = state.now();
            if !self.edit.send(&revision, before, at).await? {
                return Err(on_its_way());
            }
            let control = match prepared.replaces {
                true => json!({"requiredRevisionId": revision}),
                false => json!({"targetRevisionId": revision}),
            };
            let body = json!({"requests": prepared.requests, "writeControl": control});
            let adapter = crate::files::drive::google(state).await?;
            let call = call(self.connection, WRITE_MS);
            let sent = adapter.change_document(&call, self.drive_file, &body);
            let e = match sent.await {
                Ok(revision) => {
                    return self
                        .landed(
                            revision,
                            prepared.expected.as_ref(),
                            last,
                            prepared.replaces,
                        )
                        .await;
                }
                Err(e) => e,
            };
            if !undone(e) {
                let settled = self
                    .settle(&revision, at, prepared.expected.as_ref(), last)
                    .await?;
                return match settled {
                    Settled::Answer(answer) => Ok(answer),
                    Settled::Again => Err(unreached(DriveError::Server)),
                };
            }
            self.edit.forget().await?;
            before = None;
            if e != DriveError::Refused(400) {
                return Err(unreached(e));
            }
            // Google says the same to a revision that is too old and to a request that it
            // doesn't like. The document tells them apart.
            let (now, theirs) = self.fetch().await?;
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

fn moved(revision: String, why: impl std::fmt::Display) -> EditedGoogle {
    EditedGoogle::Moved {
        revision: Some(revision),
        why: format!("That doesn't fit any more: {why}."),
    }
}
