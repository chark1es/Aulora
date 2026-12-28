//! Google Docs, Sheets and Slides that are open. They stay in Google: they are read there part
//! after part, and what someone types is written there in their own name. There is no stream for
//! them, so an open one is looked at again from time to time.

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    documents::{Content, Edits},
    files::{
        EditedGoogle, GoogleContent, GoogleKind, GoogleTab, OpenGoogle, OpenedGoogle, ReadGoogle,
    },
};
use aulora_client_files::{
    session::{Draft, Effect, Request, Session, State, Stop, Target},
    view::{self, Step},
};

use crate::{
    Fresh, Now, Rescued, Say,
    file::EDITS_SLOT,
    hub::{Asked, Hub, NO_CHANCE, is_gone, later},
    keeper::Slot,
    words::{refusal, typed},
};

/// What someone types leaves after this pause. Google counts requests.
const TYPING_MS: u64 = 1_500;
/// An open document is looked at this often.
const LOOK_MS: u64 = 60_000;
/// The first cells of a sheet, before its size is known.
const FIRST: &str = "A1:Z200";

const TRASHED: &str = "This document is in Google’s trash.";
const BUSY: &str = "Others are writing in this document all the time. Try again.";
const ODD: &str = "Google sent something odd. Try again.";
const CANT_EDIT: &str = "This document can’t be changed here.";

/// An open Google document.
pub struct Doc {
    id: Id,
    views: u32,
    opened: Option<OpenedGoogle>,
    fresh: Fresh,
    /// The tab that somebody chose.
    tab: Option<String>,
    /// Another reading has another number. An answer to an older one doesn't count.
    round: u32,
    reading: Option<view::Google>,
    /// The cells of a sheet that are in view.
    cells: Option<GoogleContent>,
    problem: Option<String>,
    session: Option<Session>,
    leaves: Option<u64>,
    look_at: Option<u64>,
    looking: bool,
}

impl Doc {
    pub fn opened(&self) -> Option<&OpenedGoogle> {
        self.opened.as_ref()
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// What is there of the tab that is shown.
    pub fn content(&self) -> Option<&Content> {
        if let Some(cells) = &self.cells {
            return Some(&cells.content);
        }
        Some(&self.reading.as_ref()?.seen()?.content)
    }

    pub fn tabs(&self) -> &[GoogleTab] {
        if let Some(cells) = &self.cells {
            return &cells.tabs;
        }
        let seen = self.reading.as_ref().and_then(view::Google::seen);
        seen.map(|seen| seen.tabs.as_slice()).unwrap_or_default()
    }

    /// The tab that is shown.
    pub fn tab(&self) -> Option<&str> {
        if let Some(cells) = &self.cells {
            return Some(&cells.tab);
        }
        let seen = self.reading.as_ref().and_then(view::Google::seen);
        seen.map(|seen| seen.tab.as_str())
    }

    pub fn can_edit(&self) -> bool {
        if let Some(cells) = &self.cells {
            return cells.can_edit;
        }
        let seen = self.reading.as_ref().and_then(view::Google::seen);
        seen.is_some_and(|seen| seen.can_edit)
    }

    fn revision(&self) -> Option<&str> {
        if let Some(cells) = &self.cells {
            return Some(&cells.revision);
        }
        let seen = self.reading.as_ref()?.seen()?;
        Some(&seen.revision)
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn saving(&self) -> State {
        self.session.as_ref().map_or(State::Saved, Session::state)
    }

    pub fn stop(&self) -> Option<&Stop> {
        self.session.as_ref()?.stop()
    }

    pub fn unsaved(&self) -> Option<Edits> {
        self.session.as_ref()?.unsaved()
    }

    fn is_sheet(&self) -> bool {
        let kind = self.opened.as_ref().map(|it| it.file.kind);
        kind == Some(GoogleKind::Spreadsheet)
    }

    fn slot(&self) -> Slot {
        Slot::new(stream(&self.id), EDITS_SLOT)
    }

    fn write_down(&self, hub: &mut Hub) {
        match self.session.as_ref().and_then(Session::draft) {
            Some(draft) => hub.keep(self.slot(), draft),
            None => hub.forget(self.slot()),
        }
    }

    /// Reads the tab that is shown from its beginning.
    fn read(&mut self, hub: &mut Hub) {
        if !hub.is_online() {
            return;
        }
        self.round += 1;
        let (doc, round) = (self.id.clone(), self.round);
        self.problem = None;
        if self.is_sheet() {
            let question = ReadGoogle {
                google: doc.clone(),
                tab: self.tab.clone(),
                range: Some(FIRST.into()),
                revision: None,
                part: 0,
            };
            hub.send(question, Asked::Cells { doc, round });
            return;
        }
        let reading = view::Google::new(doc.clone(), self.tab.clone());
        if let Some(question) = reading.next() {
            hub.send(question, Asked::ReadDoc { doc, round });
        }
        self.reading = Some(reading);
    }

    fn look(&mut self, hub: &mut Hub) {
        if hub.is_online() && !std::mem::replace(&mut self.looking, true) {
            let google = self.id.clone();
            hub.send(OpenGoogle { google }, Asked::OpenDoc(self.id.clone()));
        }
    }
}

/// It is no stream of the server's. The device keeps what was typed under this name.
fn stream(doc: &Id) -> String {
    format!("google:{doc}")
}

#[derive(Default)]
pub(crate) struct Docs {
    open: BTreeMap<Id, Doc>,
}

impl Docs {
    pub fn get(&self, id: &Id) -> Option<&Doc> {
        self.open.get(id)
    }

    pub fn edited(&self) -> Vec<Id> {
        let unsaved = |doc: &&Doc| doc.unsaved().is_some();
        self.open
            .values()
            .filter(unsaved)
            .map(|doc| doc.id.clone())
            .collect()
    }

    fn enter(&mut self, hub: &mut Hub, id: &Id) -> &mut Doc {
        self.open.entry(id.clone()).or_insert_with(|| {
            let new = Doc {
                id: id.clone(),
                views: 0,
                opened: None,
                fresh: Fresh::Loading,
                tab: None,
                round: 0,
                reading: None,
                cells: None,
                problem: None,
                session: None,
                leaves: None,
                look_at: None,
                looking: false,
            };
            hub.load(new.slot());
            new
        })
    }

    pub fn open(&mut self, hub: &mut Hub, id: &Id) {
        let doc = self.enter(hub, id);
        doc.views += 1;
        if doc.views == 1 {
            doc.look(hub);
        }
    }

    /// Goes on with what wasn't saved before a restart, without a view.
    pub fn resume(&mut self, hub: &mut Hub, id: &Id) {
        self.enter(hub, id);
    }

    pub fn close(&mut self, id: &Id) {
        if let Some(doc) = self.open.get_mut(id) {
            doc.views = doc.views.saturating_sub(1);
            if doc.views == 0 && doc.leaves.is_some() {
                doc.leaves = Some(0);
            }
        }
        self.sweep(id);
    }

    fn sweep(&mut self, id: &Id) {
        let over = |doc: &Doc| doc.views == 0 && doc.unsaved().is_none();
        if self.open.get(id).is_some_and(over) {
            self.open.remove(id);
        }
    }

    pub fn loaded(&mut self, slot: &Slot, text: &str, now: Now) {
        let id = slot.stream.strip_prefix("google:").and_then(Id::new);
        if let Some(doc) = id.as_ref().and_then(|id| self.open.get_mut(id))
            && doc.session.is_none()
            && let Ok(draft) = serde_json::from_str::<Draft>(text)
        {
            doc.session = Some(Session::restore(draft));
            doc.leaves = Some(now.ticks);
        }
    }

    pub fn show_tab(&mut self, hub: &mut Hub, id: &Id, tab: String) {
        if let Some(doc) = self.open.get_mut(id) {
            doc.tab = Some(tab);
            (doc.reading, doc.cells) = (None, None);
            doc.read(hub);
            hub.say(Say::Doc(id.clone()));
        }
    }

    /// Somebody scrolls to these cells of the sheet that is shown.
    pub fn show_cells(&mut self, hub: &mut Hub, id: &Id, at: (u32, u32), count: (u32, u32)) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        let Some(cells) = &doc.cells else { return };
        let own = cells.tabs.iter().find(|tab| tab.id == cells.tab);
        let Some(size) = own.and_then(|tab| tab.size) else {
            return;
        };
        if let Some(question) = view::cells(id, &cells.tab, at, count, size) {
            doc.round += 1;
            let asked = Asked::Cells {
                doc: id.clone(),
                round: doc.round,
            };
            hub.send(question, asked);
        }
    }

    pub fn opened(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        answer: Result<OpenedGoogle, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        doc.looking = false;
        doc.look_at = Some(now.ticks + LOOK_MS);
        hub.wake(now.ticks + LOOK_MS);
        match answer {
            Ok(opened) => {
                let old = doc.opened.as_ref().map(|it| it.file.modified_at);
                let newer = old != Some(opened.file.modified_at);
                doc.problem = opened.trashed.then(|| TRASHED.to_owned());
                doc.opened = Some(opened);
                doc.fresh = Fresh::Now;
                // Whoever types here hears of others' changes with the answer.
                if doc.views > 0 && newer && doc.unsaved().is_none() {
                    doc.read(hub);
                }
            }
            Err(why) if is_gone(&why) => return self.gone(hub, id, &refusal(&why)),
            Err(why) => doc.problem = Some(why.message),
        }
        hub.say(Say::Doc(id.clone()));
    }

    pub fn read(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        round: u32,
        answer: Result<GoogleContent, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id).filter(|doc| doc.round == round) else {
            return;
        };
        let Some(reading) = &mut doc.reading else {
            return;
        };
        match answer.map(|part| reading.take(part)) {
            Ok(Ok(Step::More | Step::Again)) => match reading.next() {
                Some(question) => {
                    let doc = id.clone();
                    hub.send(question, Asked::ReadDoc { doc, round });
                }
                None => doc.problem = Some(BUSY.into()),
            },
            Ok(Ok(Step::Done)) => doc.arrived(hub),
            Ok(Err(_)) => doc.problem = Some(ODD.into()),
            Err(why) => doc.unread(hub, &why, now),
        }
        hub.say(Say::Doc(id.clone()));
    }

    pub fn cells(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        round: u32,
        answer: Result<GoogleContent, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id).filter(|doc| doc.round == round) else {
            return;
        };
        match answer {
            Ok(cells) => {
                doc.cells = Some(cells);
                doc.arrived(hub);
            }
            Err(why) => doc.unread(hub, &why, now),
        }
        hub.say(Say::Doc(id.clone()));
    }

    pub fn edit(&mut self, hub: &mut Hub, id: &Id, edits: Edits, now: Now) -> Result<(), String> {
        let doc = self.open.get_mut(id).ok_or(CANT_EDIT)?;
        let revision = doc.revision().map(str::to_owned);
        let (true, Some(revision)) = (doc.can_edit(), revision) else {
            return Err(CANT_EDIT.into());
        };
        let of_doc = doc.opened.as_ref().map(|it| it.file.kind) == Some(GoogleKind::Document);
        let target = Target::Google {
            google: id.clone(),
            revision,
            // Steps of a spreadsheet name their sheet.
            tab: doc.tab().filter(|_| of_doc).map(str::to_owned),
        };
        let session = doc
            .session
            .get_or_insert_with(|| Session::new(target.clone()));
        let others = match (session.target(), &target) {
            (Target::Google { tab: old, .. }, Target::Google { tab: new, .. }) => old != new,
            _ => true,
        };
        if session.draft().is_none() && session.stop().is_none() {
            // The revision after the last save is newer than the one that was read.
            if others {
                session.resume(target, None);
            }
        } else if others {
            return Err("Wait until the other tab is saved.".into());
        }
        if !session.push(edits) {
            return Err(CANT_EDIT.into());
        }
        doc.write_down(hub);
        let at = now.ticks + TYPING_MS;
        doc.leaves = Some(at);
        hub.wake(at);
        hub.say(Say::Doc(id.clone()));
        Ok(())
    }

    pub fn edited_answer(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        answer: Result<EditedGoogle, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        let Some(session) = &mut doc.session else {
            return;
        };
        let effect = match &answer {
            Ok(edited) => session.answered_google(Ok(edited.clone()), now.ticks),
            Err(why) => session.answered_google(Err(Some(why)), now.ticks),
        };
        let gone = session.stop() == Some(&Stop::Gone);
        doc.write_down(hub);
        match effect {
            Effect::Saved { .. } => doc.leaves = Some(now.ticks),
            Effect::Later(at) => {
                doc.leaves = Some(at);
                hub.wake(at);
            }
            Effect::SignIn => {}
            Effect::Stopped if gone => {
                return self.gone(hub, id, "You can’t use this document any more.");
            }
            // How it is now belongs beside what was typed.
            Effect::Stopped => doc.read(hub),
        }
        hub.say(Say::Doc(id.clone()));
        self.pump(hub, now);
        self.sweep(id);
    }

    /// Somebody has looked at what stopped the saving, as for a file.
    pub fn go_on(&mut self, hub: &mut Hub, id: &Id, unsaved: Option<Edits>, now: Now) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        let Some(revision) = doc.revision().map(str::to_owned) else {
            return;
        };
        let of_doc = doc.opened.as_ref().map(|it| it.file.kind) == Some(GoogleKind::Document);
        let target = Target::Google {
            google: id.clone(),
            revision,
            tab: doc.tab().filter(|_| of_doc).map(str::to_owned),
        };
        if let Some(session) = &mut doc.session {
            session.resume(target, unsaved);
            doc.leaves = Some(now.ticks);
            doc.write_down(hub);
        }
        hub.say(Say::Doc(id.clone()));
        self.pump(hub, now);
    }

    pub fn pump(&mut self, hub: &mut Hub, now: Now) {
        let Some(epoch) = hub.epoch else { return };
        for doc in self.open.values_mut() {
            if doc.fresh.is_gone() {
                continue;
            }
            match doc.look_at {
                Some(at) if doc.views > 0 && at <= now.ticks => {
                    doc.look_at = None;
                    doc.look(hub);
                }
                Some(at) if doc.views > 0 => hub.wake(at),
                _ => {}
            }
            match doc.leaves {
                Some(at) if at > now.ticks => {
                    hub.wake(at);
                    continue;
                }
                Some(_) => {}
                None => continue,
            }
            let (Some(session), Some(id)) = (&mut doc.session, hub.new_id()) else {
                hub.tell(NO_CHANCE);
                continue;
            };
            if let Some(Request::Google(edit)) = session.next(|| id, epoch, now.ticks) {
                doc.leaves = None;
                doc.write_down(hub);
                hub.send(edit, Asked::EditDoc(doc.id.clone()));
                hub.say(Say::Doc(doc.id.clone()));
            }
        }
    }

    pub fn gone(&mut self, hub: &mut Hub, id: &Id, why: &str) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        let text = doc.unsaved().map(|edits| typed(&edits)).unwrap_or_default();
        if !text.is_empty() {
            let name = doc.opened.as_ref().and_then(|it| it.file.name.clone());
            hub.say(Say::Rescue(vec![Rescued {
                file: id.clone(),
                name,
                text,
            }]));
        }
        hub.purge(vec![stream(id)]);
        (doc.opened, doc.reading, doc.cells) = (None, None, None);
        (doc.session, doc.leaves, doc.look_at) = (None, None, None);
        doc.round += 1;
        doc.fresh = Fresh::Gone(why.to_owned());
        hub.say(Say::Doc(id.clone()));
        self.sweep(id);
    }

    pub fn all_gone(&mut self, hub: &mut Hub, why: &str) {
        let all: Vec<Id> = self.open.keys().cloned().collect();
        for id in all {
            self.gone(hub, &id, why);
        }
    }

    pub fn online(&mut self, hub: &mut Hub, now: Now) {
        for doc in self.open.values_mut() {
            doc.looking = false;
            if let Some(session) = &mut doc.session {
                session.go_on();
                doc.leaves = Some(now.ticks);
            }
            if doc.views > 0 && !doc.fresh.is_gone() {
                doc.look(hub);
            }
        }
        self.pump(hub, now);
    }

    pub fn offline(&mut self, hub: &mut Hub, now: Now) {
        for doc in self.open.values_mut() {
            doc.fresh.ages(now.server);
            hub.say(Say::Doc(doc.id.clone()));
        }
    }
}

impl Doc {
    /// The tab is here as a whole.
    fn arrived(&mut self, hub: &mut Hub) {
        let file = self.id.clone();
        let nothing = self.unsaved().is_none();
        let read = matches!(self.stop(), Some(Stop::Read { review }) if review.is_empty());
        let revision = self.revision().map(str::to_owned);
        if let (true, true, Some(revision)) = (nothing, read, revision) {
            let tab = self.tab().map(str::to_owned);
            let is_sheet = self.is_sheet();
            if let Some(session) = &mut self.session {
                let target = Target::Google {
                    google: file.clone(),
                    revision,
                    tab: tab.filter(|_| !is_sheet),
                };
                session.resume(target, None);
            }
        }
        hub.say(Say::Reread(file));
    }

    fn unread(&mut self, hub: &mut Hub, why: &Failure, now: Now) {
        self.problem = Some(refusal(why));
        if why.retry_after_ms.is_some() {
            let at = later(why, now);
            // The next look reads it again.
            self.opened = None;
            self.look_at = Some(at);
            hub.wake(at);
        }
    }
}
