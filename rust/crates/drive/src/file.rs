//! Files that are open: what is known of each, what it holds, its pages, its versions, and what
//! someone types into it. All tabs and windows on one file share one [`Sheet`].

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    documents::{Content, Edits},
    files::{
        Conflict, Conflicts, CopyOf, DriveLink, Edited, File, GetLink, Open, Opened, Side, Version,
        Viewed,
    },
};
use aulora_client_chat::merge::joined;
use aulora_client_edit::{
    look::{text_changes, with_steps, without_steps},
    structure::{is_structure, waits},
};
use aulora_client_files::{
    conflict::Compared,
    history::Versions,
    session::{Draft, Effect, Request, Session, State, Stop, Target},
    steps::{Go, Steps, Way},
    view::{Reading, Step},
    viewer::{Can, Shown, Viewer, shown},
};
use serde_json::Value;

use crate::{
    Fresh, Now, Rescued, Say, Want,
    back::Gone,
    hub::{Asked, Hub, NO_CHANCE, is_gone, later},
    keeper::Slot,
    keeps::{CONTENT_SLOT, FILE_SLOT, KeptContent, KeptFile, stream},
    words::{refusal, typed},
};

/// What someone types leaves after this pause.
const TYPING_MS: u64 = 800;
pub(crate) const EDITS_SLOT: &str = "drive/edits";

const DELETED: &str = "This file was deleted. It can be brought back for 30 days.";
const NOT_HERE: &str = "This file isn’t on this device. It opens once you’re connected.";
/// What was changed has no words that could be copied.
pub(crate) const UNSENT: &str =
    "A change that you made to a file is lost: the file is gone, or you can’t use it any more.";
const UNDECIDED: &str = "Changes that you made to a file aren’t saved yet. Open it to decide.";
const CANT_EDIT: &str = "This file can’t be changed here.";
/// What a view says while [`Sheet::is_unknown`] or [`Doc::is_unknown`](crate::Doc::is_unknown).
pub const UNREADABLE: &str = "This device can’t read what you may have typed here before, so nothing can be changed yet. \
                              It tries again by itself.";
pub(crate) const PERHAPS_LOST: &str = "A file is gone, or you can’t use it any more. This device couldn’t read whether you had \
                                       typed something there.";
pub(crate) const STILL_READING: &str =
    "What you typed here before is still being read. Try again in a moment.";
/// Its places are those of somebody else's version, and what was typed before has others.
const UNDECIDED_HERE: &str = "Decide first what happens with what you typed before.";
/// So often the device is asked for what was typed in a file that nobody may see any more. That is
/// about a quarter of a minute. After that it is erased unread.
pub(crate) const LAST_TRIES: u32 = 5;
const READ_ONLY: &str = "You can still read this file, but not change it any more.";

/// What somebody typed before a restart, or nothing if they didn't. An error if nobody can say, also
/// about a text that this version doesn't understand: then it isn't nothing.
pub(crate) fn recalled(text: Option<&str>) -> Result<Option<Draft>, ()> {
    match text {
        None => Err(()),
        Some("") => Ok(None),
        Some(text) => serde_json::from_str(text).map(Some).map_err(drop),
    }
}

/// What becomes of the version that is shown, if somebody puts their text over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// What others have changed stays, and the rest of this person's changes comes to it.
    Add,
    /// This person's whole text stands there instead.
    Replace,
    /// Nobody else has changed anything. The same is tried once more.
    Again,
}

/// What a button offers, for the version that somebody sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PutOver {
    pub revision: i64,
    pub how: How,
}

/// An open file.
pub struct Sheet {
    id: Id,
    views: u32,
    file: Option<File>,
    fresh: Fresh,
    shown: Option<Shown>,
    copy_of: Option<CopyOf>,
    conflicts: Vec<Conflict>,
    /// Versions whose content somebody wants, with what is there of it.
    readings: BTreeMap<i64, Reading>,
    /// Why the content of a version isn't coming.
    problems: BTreeMap<i64, String>,
    /// The version that the views show.
    current: Option<i64>,
    versions: Option<Versions>,
    versions_asked: bool,
    links: BTreeMap<Id, Option<DriveLink>>,
    session: Option<Session>,
    /// What each version has become by a save from here alone.
    own: BTreeMap<i64, i64>,
    /// One's own changes since the file was opened.
    steps: Steps,
    /// One of them is on its way back or forth: the number of the act, and whether the old
    /// version goes beside the current one.
    going: Option<(u64, Go, bool)>,
    leaves: Option<u64>,
    /// The version of the draft that has what leaves next. It has to be on the disk first.
    needs: u64,
    /// The server says that it is gone, as an answer to an edit. It says the same to whoever
    /// may only read it, so that is asked for first.
    doubt: bool,
    /// Charts in it show old numbers until Excel opens it.
    stale_charts: bool,
    opening: bool,
    /// Something is new, and nobody has asked yet.
    stale: bool,
    not_before: u64,
    /// The device has been asked for what it keeps, and hasn't answered.
    loading: u8,
    /// Nobody knows yet whether something was typed here before a restart. Typing now would take
    /// its place, so nobody can before that.
    unread: bool,
    /// The device has answered, and can't read it. It is asked again, and nothing counts as "there
    /// is none" meanwhile.
    unknown: bool,
    /// Whether it can be changed once that is known.
    may: bool,
    /// See [`Sheet::is_apart`].
    apart: bool,
    /// Access has ended, and nobody knows yet what was typed here: so often the device is still
    /// asked.
    tries: Option<u32>,
}

impl Sheet {
    fn new(id: Id) -> Self {
        Self {
            id,
            views: 0,
            file: None,
            fresh: Fresh::Loading,
            shown: None,
            copy_of: None,
            conflicts: vec![],
            readings: BTreeMap::new(),
            problems: BTreeMap::new(),
            current: None,
            versions: None,
            versions_asked: false,
            links: BTreeMap::new(),
            session: None,
            own: BTreeMap::new(),
            steps: Steps::default(),
            going: None,
            leaves: None,
            needs: 0,
            doubt: false,
            stale_charts: false,
            opening: false,
            stale: true,
            not_before: 0,
            loading: 0,
            unread: false,
            unknown: false,
            may: false,
            apart: false,
            tries: None,
        }
    }

    /// Asks the device for what was typed here.
    fn recall(&mut self, hub: &mut Hub) {
        self.unread = true;
        self.show();
        hub.load(self.slot(EDITS_SLOT));
    }

    /// Whether it can be changed now.
    fn show(&mut self) {
        if let Some(shown) = &mut self.shown {
            shown.edit = self.may && !self.unread && !self.apart;
        }
    }

    fn take_shown(&mut self, shown: Shown) {
        self.may = shown.edit;
        self.shown = Some(shown);
        self.show();
    }

    pub fn file(&self) -> Option<&File> {
        self.file.as_ref()
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// The device is still looking what it has of the file. Until it is done, nobody knows whether
    /// what is missing needs a connection.
    pub fn is_reading(&self) -> bool {
        self.loading > 0
    }

    /// What was typed here before a restart isn't known yet. A view that shows the file already
    /// takes it over once this is false, also if the version is still the same.
    pub fn is_unread(&self) -> bool {
        self.unread
    }

    /// The device can't read what was typed here before, or whether there was anything. It tries
    /// again by itself. Say [`UNREADABLE`](crate::UNREADABLE), and offer
    /// [`Drive::start_without_draft`](crate::Drive::start_without_draft).
    pub fn is_unknown(&self) -> bool {
        self.unknown
    }

    /// The device can still say what was typed here. Until then nothing of it may be erased.
    fn waits(&self) -> bool {
        self.loading > 0 || self.unread && self.tries != Some(0)
    }

    fn knows(&mut self) {
        (self.unread, self.unknown) = (false, false);
        self.show();
    }

    /// With what it is shown, and why it can't be changed. Nothing until the server or the
    /// device has said what it is. It can't be changed either while it [is
    /// unread](Self::is_unread), which takes a moment.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// How to go one of one's own changes back, or forth again. Nothing while something isn't
    /// saved, or two versions wait for a decision.
    pub fn way(&self, go: Go) -> Option<Way> {
        let rests = self.saving() == State::Saved && self.going.is_none();
        let file = self.file.as_ref().filter(|file| file.can_edit)?;
        if !rests || !self.conflicts.is_empty() || file.deleted_at.is_some() {
            return None;
        }
        self.steps.way(go, file.revision)
    }

    pub(crate) fn goes(&mut self, act: u64, go: Go, beside: bool) {
        self.going = Some((act, go, beside));
    }

    /// An act came to its end. `saved` is the version that is current by it, unless it went
    /// beside another one.
    pub(crate) fn went(&mut self, act: u64, saved: Option<Result<i64, ()>>) {
        let Some((_, go, beside)) = self.going.filter(|(own, ..)| *own == act) else {
            return;
        };
        self.going = None;
        match saved {
            Some(Ok(revision)) if !beside => self.steps.went(go, revision),
            Some(_) => self.steps.is_beside(),
            // Nothing was changed, so it can be tried again.
            None => {}
        }
    }

    pub fn copy_of(&self) -> Option<&CopyOf> {
        self.copy_of.as_ref()
    }

    /// The version whose content is on screen, and what is there of it so far.
    pub fn content(&self) -> Option<(i64, &Content)> {
        let revision = self.current?;
        Some((revision, self.readings.get(&revision)?.content()?))
    }

    /// The same for any version that [`Drive::read_version`](crate::Drive::read_version) asked for.
    pub fn content_of(&self, revision: i64) -> Option<&Content> {
        self.readings.get(&revision)?.content()
    }

    /// Parts that are there, and all of them once that is known.
    pub fn progress(&self, revision: i64) -> (usize, Option<usize>) {
        let reading = self.readings.get(&revision);
        reading.map_or((0, None), Reading::progress)
    }

    /// Why the content of a version can't be shown.
    pub fn problem(&self, revision: i64) -> Option<&str> {
        self.problems.get(&revision).map(String::as_str)
    }

    /// Latest first. Nothing before [`Drive::history`](crate::Drive::history).
    pub fn versions(&self) -> Option<&Versions> {
        self.versions.as_ref()
    }

    pub fn conflicts(&self) -> &[Conflict] {
        &self.conflicts
    }

    /// The two versions of a conflict, for a view that shows them. Give it back with the
    /// decision.
    pub fn compare(&self, conflict: i64) -> Option<Compared> {
        let conflict = self.conflicts.iter().find(|it| it.id == conflict)?;
        Some(Compared::new(self.file.as_ref()?, conflict.clone()))
    }

    /// Links to Google Drive. One that is `None` isn't known yet.
    pub fn links(&self) -> impl Iterator<Item = (&Id, Option<&DriveLink>)> {
        self.links.iter().map(|(id, link)| (id, link.as_ref()))
    }

    /// Whether what was typed is saved. Say it beside the name.
    pub fn saving(&self) -> State {
        self.session.as_ref().map_or(State::Saved, Session::state)
    }

    /// Why nothing is saved until somebody has looked.
    pub fn stop(&self) -> Option<&Stop> {
        self.session.as_ref()?.stop()
    }

    /// The views show how the file is now, and what this person typed stands apart from it, until
    /// they have decided. Nobody can type into it meanwhile: the places in both aren't the same.
    pub fn is_apart(&self) -> bool {
        self.apart
    }

    fn set_apart(&mut self, apart: bool) {
        self.apart = apart;
        self.show();
    }

    /// All of the text as this person wrote it, for an editor to show and to go on from. Nothing if
    /// it is the same as [`content`](Self::content), or [apart](Self::is_apart) from what is shown.
    pub fn own_text(&self) -> Option<&str> {
        let session = self.session.as_ref().filter(|_| !self.apart)?;
        let own = session.draft().is_some() || session.stop().is_some();
        session.whole().filter(|_| own)
    }

    /// The text of a version, if all of it is here.
    fn text_of(&self, revision: i64) -> Option<String> {
        let reading = self.readings.get(&revision)?;
        match reading.content().filter(|_| reading.next().is_none())? {
            Content::Text(text) => Some(text.text.concat()),
            _ => None,
        }
    }

    /// Makes the whole text of a draft that came without it, once the version that it was written for
    /// is here.
    fn find_whole(&mut self) {
        let Some(session) = self.session.as_ref().filter(|it| it.whole().is_none()) else {
            return;
        };
        // After others' changes were put into it, the places are of a text that nobody can read.
        if matches!(session.stop(), Some(Stop::Read { .. })) {
            return;
        }
        let whole = base_of(session)
            .zip(session.unsaved())
            .and_then(|(base, edits)| with_steps(&self.text_of(base)?, &edits));
        if let Some(session) = &mut self.session {
            session.set_whole(whole);
        }
    }

    /// The steps that put this person's text over the version that is shown, the text after them, and
    /// what that does. Nothing if one of the two isn't here, and then nothing may be given up.
    fn over(&self) -> Option<(Option<Edits>, String, How)> {
        let session = self.session.as_ref().filter(|_| self.may)?;
        let (stop, whole) = (session.stop()?, session.whole()?);
        let unsaved = session.unsaved()?;
        if !self.apart {
            // Nobody else has changed anything, so the same can be tried once more.
            let same = matches!(stop, Stop::Refused(_)) && self.current == base_of(session);
            return same.then(|| (Some(unsaved), whole.to_owned(), How::Again));
        }
        let there = self.text_of(self.current?)?;
        let (text, how) = match self.with_the_rest() {
            Some(text) => (text, How::Add),
            None => (whole.to_owned(), How::Replace),
        };
        // Places in it are counted from here on, so it has to be the very text of the server.
        let (steps, text) = text_changes(&there, &text)?;
        let edits = (!steps.is_empty()).then_some(Edits::Text(steps));
        Some((edits, text, how))
    }

    /// The server has put others' changes into what was saved first. This is that version with the
    /// rest of this person's changes too. Nothing if they were about the same lines: then only the
    /// person can say what stands there.
    fn with_the_rest(&self) -> Option<String> {
        let session = self.session.as_ref().filter(|_| self.apart)?;
        if !matches!(session.stop(), Some(Stop::Read { .. })) {
            return None;
        }
        let whole = session.whole()?;
        let before = without_steps(whole, &session.unsaved()?)?;
        joined(&before, whole, &self.text_of(self.current?)?)
    }

    /// What [`Drive::put_over`](crate::Drive::put_over) would do now, if it can be offered. Give it
    /// back as it was shown.
    pub fn put_over(&self) -> Option<PutOver> {
        let (_, _, how) = self.over()?;
        let revision = self.current?;
        Some(PutOver { revision, how })
    }

    /// All that was typed and isn't known to be saved, in the order of typing. The first step
    /// counts places in the version of [`Sheet::target`].
    pub fn unsaved(&self) -> Option<Edits> {
        self.session.as_ref()?.unsaved()
    }

    pub fn target(&self) -> Option<&Target> {
        self.session.as_ref().map(Session::target)
    }

    pub fn has_stale_charts(&self) -> bool {
        self.stale_charts
    }

    /// Somebody else has saved since, and this device hasn't shown it yet.
    pub fn is_behind(&self) -> bool {
        let own = self.current.zip(self.file.as_ref());
        own.is_some_and(|(current, file)| current < file.revision)
    }

    fn slot(&self, name: &'static str) -> Slot {
        Slot::new(stream(&self.id), name)
    }

    /// Whether the server reads out what is in it, also for an older version.
    pub fn can_read(&self) -> bool {
        self.has_content()
    }

    fn has_content(&self) -> bool {
        let viewer = self.shown.as_ref().map(|shown| shown.viewer);
        matches!(
            viewer,
            Some(Viewer::Text(_) | Viewer::Grid | Viewer::Word | Viewer::Workbook | Viewer::Deck)
        )
    }
}

pub(crate) struct Sheets {
    open: BTreeMap<Id, Sheet>,
    can: Can,
}

/// Something about a file that the other parts have to know.
#[derive(Default)]
pub(crate) struct News {
    /// It is like this now.
    pub learned: Option<File>,
    /// Nobody here may see it any more, or it is deleted, and why.
    pub ended: Option<String>,
    /// All of its current content is here.
    pub whole: bool,
}

impl Sheets {
    pub fn new(can: Can) -> Self {
        Self {
            open: BTreeMap::new(),
            can,
        }
    }

    pub fn get(&self, id: &Id) -> Option<&Sheet> {
        self.open.get(id)
    }

    pub fn get_mut(&mut self, id: &Id) -> Option<&mut Sheet> {
        self.open.get_mut(id)
    }

    /// Files with something that isn't saved. They go on after a restart.
    pub fn edited(&self) -> Vec<Id> {
        let unsaved = |sheet: &&Sheet| {
            let session = sheet.session.as_ref();
            // One from before the restart counts until its draft has been read.
            let unread = sheet.views == 0 && sheet.loading > 0;
            // So does one that can't be read, also at the next start.
            unread || sheet.unknown || session.is_some_and(|it| it.draft().is_some())
        };
        self.open
            .values()
            .filter(unsaved)
            .map(|it| it.id.clone())
            .collect()
    }

    pub fn open(&mut self, hub: &mut Hub, id: &Id, known: Option<&File>, now: Now) {
        let sheet = self
            .open
            .entry(id.clone())
            .or_insert_with(|| Sheet::new(id.clone()));
        sheet.views += 1;
        if sheet.views > 1 {
            // What was typed before has reached the server, and this view has none of it.
            let unsaved = sheet.unsaved().is_some();
            if let Some(revision) = sheet.current.filter(|_| sheet.has_content() && !unsaved) {
                sheet.read(hub, revision);
            }
            return;
        }
        if sheet.file.is_none() {
            sheet.file = known.cloned();
            // Its text, its content, and what was typed there.
            sheet.loading = 3;
            for name in [FILE_SLOT, CONTENT_SLOT] {
                hub.load(sheet.slot(name));
            }
            sheet.recall(hub);
        }
        sheet.stale = true;
        hub.want(Want::Follow(stream(id)));
        self.pump(hub, now);
    }

    /// Goes on with what wasn't saved before a restart, without a view.
    pub fn resume(&mut self, hub: &mut Hub, id: &Id) {
        if self.open.contains_key(id) {
            return;
        }
        let mut sheet = Sheet::new(id.clone());
        sheet.loading = 1;
        sheet.recall(hub);
        self.open.insert(id.clone(), sheet);
    }

    /// The device hasn't said yet what is kept of it, which can be something that nobody has saved.
    pub fn is_waiting(&self, id: &Id) -> bool {
        self.open.get(id).is_some_and(Sheet::waits)
    }

    /// All of which that is still open.
    pub fn waiting(&self) -> Vec<Id> {
        let open = self.open.values().filter(|sheet| sheet.waits());
        open.map(|sheet| sheet.id.clone()).collect()
    }

    pub fn ids(&self) -> Vec<Id> {
        self.open.keys().cloned().collect()
    }

    /// Whether what was typed here is newer than the content that the device keeps.
    pub fn is_newer(&self, id: &Id) -> bool {
        self.open
            .get(id)
            .is_some_and(|sheet| sheet.session.is_some())
    }

    /// A view is gone. What isn't saved stays, and is still sent.
    pub fn close(&mut self, hub: &mut Hub, id: &Id) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        sheet.views = sheet.views.saturating_sub(1);
        if sheet.views > 0 {
            return;
        }
        hub.want(Want::Leave(stream(id)));
        // What was typed last doesn't wait for the pause.
        if sheet.leaves.is_some() {
            sheet.leaves = Some(0);
        }
        self.sweep(id);
    }

    /// Forgets one that nobody looks at and that has nothing to save.
    fn sweep(&mut self, id: &Id) {
        let over = self.open.get(id).is_some_and(|sheet| {
            let unsaved = sheet.session.as_ref().and_then(Session::draft);
            let known = sheet.loading == 0 && !sheet.unread;
            sheet.views == 0 && known && unsaved.is_none()
        });
        if over {
            self.open.remove(id);
        }
    }

    /// Somebody goes on without what may be there.
    pub fn start_without(&mut self, hub: &mut Hub, id: &Id) {
        if let Some(sheet) = self.open.get_mut(id).filter(|sheet| sheet.unknown) {
            sheet.knows();
            hub.give_up(sheet.slot(EDITS_SLOT));
            hub.say(Say::File(id.clone()));
            self.sweep(id);
        }
    }

    /// What the device had, or nothing if it can't say.
    pub fn loaded(&mut self, hub: &mut Hub, slot: &Slot, text: Option<&str>, now: Now) {
        let id = slot.stream.strip_prefix("file:").and_then(Id::new);
        let Some(sheet) = id.as_ref().and_then(|id| self.open.get_mut(id)) else {
            return;
        };
        sheet.loading = sheet.loading.saturating_sub(1);
        if slot.name == EDITS_SLOT {
            let draft = recalled(text);
            if sheet.session.is_some() || draft.is_ok() {
                hub.was_read(&Some(slot.clone()));
                sheet.knows();
            } else {
                hub.unread(Some(slot.clone()), now);
                sheet.unknown = true;
                sheet.tries = sheet.tries.map(|tries| tries.saturating_sub(1));
            }
            if sheet.session.is_none()
                && let Ok(Some(draft)) = draft
            {
                let session = Session::restore(draft);
                if session.stop().is_some() && sheet.views == 0 {
                    hub.tell(UNDECIDED);
                }
                // The views begin with how the file is.
                sheet.set_apart(session.stop().is_some());
                sheet.session = Some(session);
                sheet.leaves = Some(now.ticks);
            }
        }
        // Without the rest, the server is asked for everything.
        let text = text.unwrap_or_default();
        match &*slot.name {
            // Access has ended meanwhile. Only its name is still needed, for what was typed.
            FILE_SLOT if sheet.fresh.is_gone() => {
                let kept = serde_json::from_str::<KeptFile>(text).ok();
                sheet.file = sheet.file.take().or(kept.map(|kept| kept.file));
            }
            FILE_SLOT if sheet.fresh == Fresh::Loading => {
                if let Ok(kept) = serde_json::from_str::<KeptFile>(text) {
                    sheet.fresh = Fresh::Old(kept.at);
                    sheet.conflicts = kept.conflicts;
                    let opened = Opened {
                        way: way(&kept.file),
                        reason: None,
                        url: None,
                        links: vec![],
                        copy_of: None,
                        file: kept.file,
                    };
                    sheet.take_shown(shown(&opened, &hub.me, self.can));
                    sheet.file = Some(opened.file);
                }
            }
            CONTENT_SLOT if sheet.current.is_none() && !sheet.fresh.is_gone() => {
                if let Ok(kept) = serde_json::from_str::<KeptContent>(text) {
                    let mut reading = Reading::new(sheet.id.clone(), kept.revision);
                    let whole = Viewed {
                        revision: kept.revision,
                        parts: 1,
                        content: kept.content,
                    };
                    if reading.take(whole).is_ok() {
                        sheet.readings.insert(kept.revision, reading);
                        sheet.current = Some(kept.revision);
                    }
                }
            }
            EDITS_SLOT => {}
            _ if sheet.is_reading() => return,
            // Now it is known what is missing.
            _ => {}
        }
        sheet.find_whole();
        let id = sheet.id.clone();
        hub.say(Say::File(id.clone()));
        self.sweep(&id);
        self.pump(hub, now);
    }

    pub fn snapshot(&mut self, hub: &mut Hub, id: &Id, data: &Value, now: Now) -> News {
        #[derive(serde::Deserialize)]
        struct Said {
            file: File,
            conflicts: Vec<Conflict>,
        }
        let Some(sheet) = self.open.get_mut(id) else {
            return News::default();
        };
        let Ok(said) = serde_json::from_value::<Said>(data.clone()) else {
            return News::default();
        };
        sheet.conflicts = said.conflicts;
        // Whoever opens it wants the address of its bytes too.
        sheet.stale = true;
        self.pump(hub, now);
        News {
            learned: Some(said.file),
            ..News::default()
        }
    }

    /// Something about an open file is another now. The event doesn't say what.
    pub fn event(&mut self, hub: &mut Hub, id: &Id, now: Now) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        sheet.stale = true;
        if let Some(versions) = &mut sheet.versions {
            versions.changed();
        }
        self.pump(hub, now);
    }

    /// Asks and sends whatever is due.
    pub fn pump(&mut self, hub: &mut Hub, now: Now) {
        let Some(epoch) = hub.epoch else { return };
        for sheet in self.open.values_mut() {
            if sheet.fresh.is_gone() {
                continue;
            }
            if sheet.not_before > now.ticks {
                hub.wake(sheet.not_before);
            } else if sheet.stale && !sheet.opening && (sheet.views > 0 || sheet.doubt) {
                (sheet.stale, sheet.opening) = (false, true);
                let file = sheet.id.clone();
                let question = Open { file: file.clone() };
                hub.ask(question, Asked::Open(file.clone()));
                hub.ask(Conflicts { file: file.clone() }, Asked::Conflicts(file));
            }
            sheet.history(hub);
            sheet.send(hub, epoch, now);
        }
    }

    pub fn opened(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        answer: Result<Opened, Failure>,
        now: Now,
    ) -> News {
        let can = self.can;
        let Some(sheet) = self.open.get_mut(id) else {
            return News::default();
        };
        sheet.opening = false;
        let opened = match answer {
            Ok(opened) => opened,
            Err(why) if is_gone(&why) => {
                return News {
                    ended: Some(refusal(&why)),
                    ..News::default()
                };
            }
            Err(why) => {
                sheet.stale = true;
                sheet.not_before = later(&why, now);
                hub.wake(sheet.not_before);
                return News::default();
            }
        };
        if opened.file.deleted_at.is_some() {
            return News {
                ended: Some(DELETED.to_owned()),
                ..News::default()
            };
        }
        if std::mem::take(&mut sheet.doubt)
            && let Some(session) = &mut sheet.session
        {
            session.is_there(READ_ONLY.into());
            sheet.write_down(hub);
            if sheet.views == 0 {
                hub.tell(UNDECIDED);
            }
        }
        sheet.fresh = Fresh::Now;
        sheet.take_shown(shown(&opened, &hub.me, can));
        sheet.copy_of = opened.copy_of;
        for link in &opened.links {
            sheet.links.entry(link.clone()).or_default();
            let asked = Asked::Link {
                file: id.clone(),
                link: link.clone(),
            };
            hub.send(GetLink { link: link.clone() }, asked);
        }
        sheet.links.retain(|link, _| opened.links.contains(link));
        let file = opened.file;
        sheet.file = Some(file.clone());
        sheet.follow(hub);
        hub.say(Say::File(id.clone()));
        self.pump(hub, now);
        News {
            learned: Some(file),
            ..News::default()
        }
    }

    pub fn conflicts(&mut self, hub: &mut Hub, id: &Id, answer: Result<Vec<Conflict>, Failure>) {
        // If it is gone, the other question says so.
        if let (Some(sheet), Ok(conflicts)) = (self.open.get_mut(id), answer) {
            sheet.conflicts = conflicts;
            hub.say(Say::File(id.clone()));
        }
    }

    /// A view has nothing of the current version, such as after an older one. Whoever typed had it
    /// on screen, so nobody may have read it.
    pub fn read_current(&mut self, hub: &mut Hub, id: &Id) {
        if let Some(sheet) = self.open.get_mut(id)
            && let Some(current) = sheet.current
            && sheet.has_content()
            && !sheet.problems.contains_key(&current)
        {
            sheet.read(hub, current);
        }
    }

    /// Somebody wants to see a version that isn't the current one.
    pub fn read_version(&mut self, hub: &mut Hub, id: &Id, revision: i64) {
        if let Some(sheet) = self.open.get_mut(id) {
            sheet.read(hub, revision);
        }
    }

    pub fn viewed(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        revision: i64,
        answer: Result<Viewed, Failure>,
        now: Now,
    ) -> News {
        let mut news = News::default();
        let Some(sheet) = self.open.get_mut(id) else {
            return news;
        };
        let Some(reading) = sheet.readings.get_mut(&revision) else {
            return news;
        };
        if reading.next().is_none() {
            // The device has found all of it since the question.
            return news;
        }
        match answer {
            Ok(part) => match reading.take(part) {
                Ok(Step::More) => {
                    let next = reading.next();
                    // What is there can be read already.
                    if sheet.current.is_none() {
                        sheet.current = Some(revision);
                    }
                    if let Some(question) = next {
                        let file = id.clone();
                        hub.send(question, Asked::View { file, revision });
                    }
                }
                Ok(Step::Done | Step::Again) => {
                    news.whole = sheet.arrived(hub, revision);
                }
                Err(_) => {
                    let odd = "The server sent something odd. Try again.";
                    sheet.fail(revision, odd.into());
                }
            },
            Err(why) if !hub.is_online() || why.retry_after_ms.is_some() => {
                // It begins again with the next look at the file.
                sheet.readings.remove(&revision);
                sheet.stale = true;
                sheet.not_before = later(&why, now);
                hub.wake(sheet.not_before);
            }
            Err(why) => sheet.fail(revision, refusal(&why)),
        }
        hub.say(Say::File(id.clone()));
        news
    }

    pub fn history(&mut self, hub: &mut Hub, id: &Id) {
        if let Some(sheet) = self.open.get_mut(id) {
            match &mut sheet.versions {
                Some(versions) => versions.again(),
                None => sheet.versions = Some(Versions::new(id.clone())),
            }
            sheet.history(hub);
        }
    }

    pub fn versions(&mut self, hub: &mut Hub, id: &Id, answer: Result<Vec<Version>, Failure>) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        sheet.versions_asked = false;
        let Some(versions) = &mut sheet.versions else {
            return;
        };
        match answer {
            Ok(more) => {
                versions.take(more);
                sheet.history(hub);
            }
            Err(why) => hub.tell(refusal(&why)),
        }
        hub.say(Say::File(id.clone()));
    }

    pub fn linked(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        link: &Id,
        answer: Result<DriveLink, Failure>,
    ) {
        if let Some(sheet) = self.open.get_mut(id)
            && let Some(own) = sheet.links.get_mut(link)
            && let Ok(answer) = answer
        {
            *own = Some(answer);
            hub.say(Say::File(id.clone()));
        }
    }

    // What someone types.

    /// Somebody typed. Each step counts places as the one before it left them.
    /// `seen` is the version that they had on screen, if it can be another one than the newest.
    pub fn edit(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        seen: Option<i64>,
        edits: Edits,
        now: Now,
    ) -> Result<(), String> {
        if self.open.get(id).is_some_and(|sheet| sheet.apart) {
            return Err(UNDECIDED_HERE.into());
        }
        self.edit_own(hub, id, seen, edits, now)
    }

    /// The same if this person's own text is still on their screen, although the views show how the
    /// file is now.
    pub fn edit_own(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        seen: Option<i64>,
        edits: Edits,
        now: Now,
    ) -> Result<(), String> {
        let sheet = self.open.get_mut(id).ok_or(NOT_HERE)?;
        if sheet.unread {
            let why = if sheet.unknown {
                UNREADABLE
            } else {
                STILL_READING
            };
            return Err(why.into());
        }
        let may = sheet.shown.is_some() && sheet.may;
        let base = seen
            .map(|seen| sheet.became(seen))
            .or(sheet.current)
            .or(sheet.file.as_ref().map(|file| file.revision));
        let (true, Some(base)) = (may, base) else {
            return Err(CANT_EDIT.into());
        };
        if let Some(why) = waits(sheet.unsaved().as_ref(), &edits) {
            return Err(why.into());
        }
        let file = id.clone();
        let target = Target::File { file, base };
        let old = sheet.session.as_ref();
        let goes_on = old
            .filter(|old| old.draft().is_some() || old.stop().is_some() || old.target() == &target);
        let before = goes_on.and_then(Session::whole).map(str::to_owned);
        let begins = old.is_none_or(|old| old.draft().is_none() && old.stop().is_none());
        let before = before.or_else(|| sheet.text_of(base).filter(|_| begins));
        let whole = before.and_then(|text| with_steps(&text, &edits));
        let session = sheet
            .session
            .get_or_insert_with(|| Session::new(target.clone()));
        if session.draft().is_none() && session.stop().is_none() && session.target() != &target {
            // Everything before is saved, and the views show a newer version.
            session.resume(target, None);
        }
        if !session.push(edits) {
            return Err(CANT_EDIT.into());
        }
        session.set_whole(whole);
        if session.stop().is_none() {
            sheet.set_apart(false);
        }
        sheet.write_down(hub);
        let at = now.ticks + TYPING_MS;
        sheet.leaves = Some(at);
        hub.wake(at);
        hub.say(Say::File(id.clone()));
        Ok(())
    }

    pub fn edited_answer(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        answer: Result<Edited, Failure>,
        now: Now,
    ) -> News {
        let Some(sheet) = self.open.get_mut(id) else {
            return News::default();
        };
        let Some(session) = &mut sheet.session else {
            return News::default();
        };
        let old = base_of(session);
        // Whoever has the version before it on screen has other places than this one.
        let moves = session.unsaved().as_ref().is_some_and(is_structure);
        let effect = match &answer {
            Ok(edited) => session.answered(Ok(edited.clone()), now.ticks),
            Err(why) => session.answered(Err(Some(why)), now.ticks),
        };
        if let (Ok(Edited::Saved { saved, merged, .. }), Some(old)) = (&answer, old)
            && saved.conflict.is_none()
        {
            sheet.steps.saved(old, saved.revision, *merged);
        }
        // Nothing but this person's own changes lies between the two.
        if let (Effect::Saved { .. }, Some(old), Some(new)) = (effect, old, base_of(session))
            && !moves
        {
            sheet.own.insert(old, new);
        }
        let stop = session.stop().cloned();
        sheet.write_down(hub);
        match (effect, stop) {
            (Effect::Saved { stale_charts }, _) => {
                sheet.stale_charts |= stale_charts;
                sheet.saved();
                sheet.leaves = Some(now.ticks);
                // An editor has the text that it sent. Of anything else it has to see what came
                // of it, such as the results of formulas.
                let text = sheet.shown.as_ref().map(|shown| shown.viewer);
                let whole = sheet.has_content() && !matches!(text, Some(Viewer::Text(_)));
                let rests = sheet.unsaved().is_none() && sheet.views > 0;
                if sheet.unsaved().is_none() {
                    sheet.set_apart(false);
                }
                if let Some(revision) = sheet.current.filter(|_| whole && rests) {
                    sheet.read(hub, revision);
                }
            }
            (Effect::Later(at), _) => {
                sheet.leaves = Some(at);
                hub.wake(at);
            }
            (Effect::SignIn, _) => {}
            // Nothing goes before that is certain. The answer to `Open` says it.
            (Effect::Stopped, Some(Stop::Gone)) => (sheet.doubt, sheet.stale) = (true, true),
            (Effect::Stopped, Some(Stop::Read { .. })) => {
                // What is on screen isn't what the server has any more.
                sheet.saved();
                sheet.stale = true;
            }
            (Effect::Stopped, Some(Stop::Moved { head, .. })) => {
                // It can be here already, and then nothing else says so to the views.
                if head.is_some() && sheet.current == head && base_of_sheet(sheet) != head {
                    sheet.set_apart(true);
                }
                sheet.stale = true;
            }
            (Effect::Stopped, _) => sheet.stale = true,
        }
        if sheet.views == 0 && sheet.stop().is_some() && !sheet.doubt {
            hub.tell(UNDECIDED);
        }
        hub.say(Say::File(id.clone()));
        self.pump(hub, now);
        self.sweep(id);
        News::default()
    }

    /// Somebody has looked at what stopped the saving. `unsaved` are the steps that are still
    /// wanted, with the places that they have in the version that is shown now.
    pub fn go_on(&mut self, hub: &mut Hub, id: &Id, unsaved: Option<Edits>, now: Now) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        let (Some(session), Some(base)) = (&mut sheet.session, sheet.current) else {
            return;
        };
        let file = id.clone();
        session.resume(Target::File { file, base }, unsaved.clone());
        let gives_up = unsaved.is_none();
        let whole = unsaved.and_then(|edits| with_steps(&sheet.text_of(base)?, &edits));
        sheet.goes_on(whole);
        if gives_up && sheet.has_content() {
            // Whoever typed had the newest text on screen, and nobody has read it since.
            sheet.read(hub, base);
        }
        sheet.leaves = Some(now.ticks);
        sheet.write_down(hub);
        hub.say(Say::File(id.clone()));
        self.pump(hub, now);
    }

    /// Puts all of this person's text over the version that is shown now. False if that isn't
    /// possible, or isn't what was `offered`, and then nothing has changed.
    pub fn put_over(&mut self, hub: &mut Hub, id: &Id, offered: PutOver, now: Now) -> bool {
        let Some(sheet) = self.open.get_mut(id) else {
            return false;
        };
        let (Some((edits, text, how)), Some(base)) = (sheet.over(), sheet.current) else {
            return false;
        };
        if (PutOver {
            revision: base,
            how,
        }) != offered
        {
            return false;
        }
        let Some(session) = &mut sheet.session else {
            return false;
        };
        let file = id.clone();
        // It is that way already if there are no steps.
        let whole = edits.is_some().then_some(text);
        session.resume(Target::File { file, base }, edits);
        sheet.goes_on(whole);
        sheet.leaves = Some(now.ticks);
        sheet.write_down(hub);
        hub.say(Say::File(id.clone()));
        self.pump(hub, now);
        true
    }

    /// Saves what doesn't fit any more over the version that it was made for. Both versions then
    /// wait for a decision. False if that isn't possible.
    pub fn save_beside(&mut self, hub: &mut Hub, id: &Id, now: Now) -> bool {
        let sheet = self.open.get_mut(id);
        let session = sheet.and_then(|sheet| {
            sheet.leaves = Some(now.ticks);
            sheet.session.as_mut()
        });
        let done = session.is_some_and(Session::beside);
        if done {
            if let Some(sheet) = self.open.get_mut(id) {
                // An editor shows their own text again. What they add belongs into that version.
                if sheet
                    .session
                    .as_ref()
                    .is_some_and(|it| it.whole().is_some())
                {
                    sheet.set_apart(false);
                }
                sheet.write_down(hub);
            }
            hub.say(Say::File(id.clone()));
            self.pump(hub, now);
        }
        done
    }

    // When things end.

    /// Nobody may see it any more, and the device hasn't said yet what was typed there. It
    /// disappears at once, and [`gone`](Self::gone) does the rest after that. If the device couldn't
    /// read it until now, it is asked a few times more.
    pub fn hide(&mut self, hub: &mut Hub, id: &Id, why: &str) {
        if let Some(sheet) = self.open.get_mut(id) {
            (sheet.fresh, sheet.stale) = (Fresh::Gone(why.to_owned()), false);
            (sheet.shown, sheet.current, sheet.versions) = (None, None, None);
            sheet.readings.clear();
            if sheet.unread && sheet.tries.is_none() {
                sheet.tries = Some(LAST_TRIES);
                hub.read_soon(&sheet.slot(EDITS_SLOT));
            }
            hub.say(Say::File(id.clone()));
        }
    }

    /// Access has ended, or it is deleted. Nothing of it stays, except for the words that
    /// nobody received. Only once it isn't [waiting](Self::is_waiting) any more.
    pub fn gone(&mut self, hub: &mut Hub, id: &Id, why: &str) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        if let Some(edits) = sheet.unsaved() {
            let text = typed(&edits);
            if text.trim().is_empty() {
                hub.tell(UNSENT);
            } else {
                let name = sheet.file.as_ref().and_then(|file| file.name.clone());
                hub.rescue(Rescued {
                    file: id.clone(),
                    name,
                    text,
                });
            }
        }
        if sheet.unknown {
            hub.tell(PERHAPS_LOST);
        }
        let views = sheet.views;
        *sheet = Sheet::new(id.clone());
        (sheet.views, sheet.stale) = (views, false);
        sheet.fresh = Fresh::Gone(why.to_owned());
        hub.purge(vec![stream(id)]);
        hub.say(Say::File(id.clone()));
        self.sweep(id);
    }

    /// Those that are gone, and that a view still shows.
    pub fn missed(&self) -> impl Iterator<Item = Gone> {
        // What was typed there comes first, and is offered when it is gone for good.
        let missed = |sheet: &&Sheet| {
            let is_done = sheet.loading == 0 && !sheet.unread;
            sheet.views > 0 && sheet.fresh.is_gone() && is_done
        };
        let all = self.open.values().filter(missed);
        all.map(|sheet| Gone::File(sheet.id.clone()))
    }

    /// A file came back, such as after somebody undid that it was deleted.
    pub fn back(&mut self, hub: &mut Hub, id: &Id, now: Now) {
        if let Some(sheet) = self.open.get_mut(id)
            && sheet.fresh.is_gone()
        {
            (sheet.fresh, sheet.stale) = (Fresh::Loading, true);
            sheet.tries = None;
            hub.want(Want::Leave(stream(id)));
            hub.want(Want::Follow(stream(id)));
            hub.say(Say::File(id.clone()));
            self.pump(hub, now);
        }
    }

    /// All but those that are still [`waiting`](Self::waiting).
    pub fn all_gone(&mut self, hub: &mut Hub, why: &str) {
        let all = self.open.values().filter(|sheet| !sheet.waits());
        let all: Vec<Id> = all.map(|sheet| sheet.id.clone()).collect();
        for id in all {
            self.gone(hub, &id, why);
        }
    }

    pub fn online(&mut self, hub: &mut Hub, now: Now) {
        for sheet in self.open.values_mut() {
            (sheet.not_before, sheet.stale) = (0, true);
            if let Some(session) = &mut sheet.session {
                session.go_on();
                sheet.leaves = Some(now.ticks);
            }
        }
        self.pump(hub, now);
    }

    pub fn offline(&mut self, hub: &mut Hub, now: Now) {
        for sheet in self.open.values_mut() {
            sheet.fresh.ages(now.server);
            (sheet.opening, sheet.versions_asked) = (false, false);
            hub.say(Say::File(sheet.id.clone()));
        }
    }

    /// The file is another one now, by what another part of the app heard.
    pub fn learn(&mut self, hub: &mut Hub, file: &File, now: Now) {
        let Some(sheet) = self.open.get_mut(&file.id) else {
            return;
        };
        let newer = sheet
            .file
            .as_ref()
            .is_none_or(|own| own.revision <= file.revision && own != file);
        if newer && !sheet.fresh.is_gone() {
            sheet.file = Some(file.clone());
            sheet.stale |= sheet.views > 0 && !sheet.opening;
            hub.say(Say::File(file.id.clone()));
            self.pump(hub, now);
        }
    }

    /// What is written down of a file whose content is here as a whole.
    pub fn whole(&self, id: &Id) -> Option<(&File, &[Conflict], &Content)> {
        let sheet = self.open.get(id)?;
        let file = sheet.file.as_ref()?;
        let reading = sheet.readings.get(&file.revision)?;
        let done = reading.next().is_none();
        Some((file, &sheet.conflicts, reading.content().filter(|_| done)?))
    }

    /// The version on this side of a conflict is to be shown beside the other.
    pub fn read_side(&mut self, hub: &mut Hub, id: &Id, compared: &Compared, side: Side) {
        self.read_version(hub, id, compared.revision(side));
    }
}

/// What a kept file can be changed with, until the server says more.
fn way(file: &File) -> aulora_api::files::Way {
    use aulora_api::files::Way;
    if file.can_edit {
        Way::EditOriginal
    } else {
        Way::View
    }
}

fn base_of(session: &Session) -> Option<i64> {
    match session.target() {
        Target::File { base, .. } => Some(*base),
        Target::Google { .. } => None,
    }
}

fn base_of_sheet(sheet: &Sheet) -> Option<i64> {
    base_of(sheet.session.as_ref()?)
}

impl Sheet {
    /// Somebody has decided. An editor shows this text now, or else the version that is there.
    fn goes_on(&mut self, whole: Option<String>) {
        if let Some(session) = &mut self.session {
            session.set_whole(whole);
        }
        self.set_apart(false);
    }

    /// The version that this one has become by what was saved here alone. A screen that shows
    /// the old one with those changes in it shows the new one.
    pub(crate) fn became(&self, seen: i64) -> i64 {
        let mut now = seen;
        // Each save makes a larger number, so this ends.
        while let Some(next) = self.own.get(&now).filter(|next| **next > now) {
            now = *next;
        }
        now
    }

    /// Asks for what a view of the current version needs.
    fn follow(&mut self, hub: &mut Hub) {
        let (Some(file), Some(_)) = (&self.file, &self.shown) else {
            return;
        };
        let revision = file.revision;
        let unsaved = self.session.as_ref().is_some_and(|it| {
            // After a stop somebody has to see how the file is now.
            it.draft().is_some() && it.stop().is_none()
        });
        // Whoever types has the newer text on screen, and the server puts both together.
        if self.current == Some(revision) || unsaved {
            return;
        }
        if self.has_content() {
            self.read(hub, revision);
        } else {
            // The view loads the bytes, or the pages of a PDF, itself.
            self.current = Some(revision);
            if self.stop().is_some() {
                self.set_apart(true);
            }
        }
    }

    fn read(&mut self, hub: &mut Hub, revision: i64) {
        self.problems.remove(&revision);
        if self.readings.contains_key(&revision) || !hub.is_online() {
            return;
        }
        let reading = Reading::new(self.id.clone(), revision);
        if let Some(question) = reading.next() {
            let file = self.id.clone();
            hub.send(question, Asked::View { file, revision });
        }
        self.readings.insert(revision, reading);
    }

    fn fail(&mut self, revision: i64, why: String) {
        self.readings.remove(&revision);
        self.problems.insert(revision, why);
    }

    /// All of a version is there. True if it is the current one.
    fn arrived(&mut self, hub: &mut Hub, revision: i64) -> bool {
        let head = self.file.as_ref().map(|file| file.revision);
        if head != Some(revision) {
            return false;
        }
        let first = self.current.is_none_or(|current| current == revision);
        self.current = Some(revision);
        self.find_whole();
        // Older ones that nobody compares go. The history asks for them again.
        let conflicts = &self.conflicts;
        let wanted = |own: i64| {
            let compared = conflicts.iter().any(|it| it.tip == own || it.base == own);
            own == revision || compared || self.versions.is_some()
        };
        self.readings.retain(|own, _| wanted(*own));
        if let Some(session) = &mut self.session
            && matches!(session.stop(), Some(Stop::Read { review }) if review.is_empty())
            && session.draft().is_none()
        {
            // Others' changes are in it, and nothing waits for a new place.
            let file = self.id.clone();
            let target = Target::File {
                file,
                base: revision,
            };
            session.resume(target, None);
            self.set_apart(false);
        }
        if !first {
            if self.stop().is_some() {
                self.set_apart(true);
            }
            hub.say(Say::Reread(self.id.clone()));
        }
        true
    }

    /// The server has what was typed, so what was read before is no longer what it has. The
    /// editor has the same text already.
    fn saved(&mut self) {
        let base = match self.session.as_ref().map(Session::target) {
            Some(Target::File { base, .. }) => *base,
            _ => return,
        };
        if self.stop().is_none() {
            self.readings
                .retain(|revision, _| Some(*revision) != self.current);
            self.current = Some(base);
        }
        if let Some(file) = &mut self.file {
            file.revision = file.revision.max(base);
        }
    }

    fn history(&mut self, hub: &mut Hub) {
        if self.versions_asked || !hub.is_online() {
            return;
        }
        if let Some(question) = self.versions.as_ref().and_then(Versions::next) {
            self.versions_asked = true;
            hub.ask(question, Asked::History(self.id.clone()));
        }
    }

    /// Gives the version of what is written down.
    fn write_down(&self, hub: &mut Hub) -> u64 {
        let slot = self.slot(EDITS_SLOT);
        match self.session.as_ref().and_then(Session::draft) {
            Some(draft) => hub.keep(slot, draft),
            None => hub.forget(slot),
        }
    }

    fn send(&mut self, hub: &mut Hub, epoch: i64, now: Now) {
        let Some(session) = &mut self.session else {
            return;
        };
        match self.leaves {
            Some(at) if at > now.ticks => {
                hub.wake(at);
                return;
            }
            None => return,
            Some(_) => {}
        }
        let Some(id) = hub.new_id() else {
            hub.tell(NO_CHANCE);
            return;
        };
        // First to the device, so that it is known after a restart that it may have arrived.
        if session.begin(|| id, epoch, now.ticks) {
            self.needs = self.write_down(hub);
        }
        if !hub.is_down(&self.slot(EDITS_SLOT), self.needs) {
            return;
        }
        let leaves = self.session.as_mut();
        if let Some(Request::File(edit)) = leaves.and_then(|it| it.leave(now.ticks)) {
            self.leaves = None;
            hub.send(edit, Asked::Edit(self.id.clone()));
            hub.say(Say::File(self.id.clone()));
        }
    }
}
