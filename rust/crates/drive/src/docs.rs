//! Google Docs, Sheets and Slides that are open. They stay in Google: they are read there part
//! after part, and what someone types is written there in their own name. There is no stream for
//! them, so an open one is looked at again from time to time.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use aulora_api::{
    Failure, Id,
    documents::{Content, Edits},
    files::{
        EditedGoogle, GoogleContent, GoogleKind, GoogleTab, GoogleView, OpenGoogle, OpenedGoogle,
        ReadGoogle,
    },
};
use aulora_client_edit::{
    grid::Area,
    same::{Seen, is_kept, is_only_mine, touches},
    structure::{is_structure, needs_version, waits},
};
use aulora_client_files::{
    session::{Effect, Request, Session, State, Stop, Target},
    trouble::{Trouble, again},
    view::{self, Step},
};

use crate::{
    Fresh, Now, Rescued, Say,
    back::Gone,
    file::{EDITS_SLOT, LAST_TRIES, PERHAPS_LOST, STILL_READING, UNREADABLE, UNSENT, recalled},
    hub::{Asked, Hub, NO_CHANCE, is_gone, later},
    keeper::Slot,
    words::{refusal, typed},
};

/// What someone types leaves after this pause. Google counts requests.
const TYPING_MS: u64 = 1_500;
/// An open document is looked at this often.
const LOOK_MS: u64 = 60_000;
/// The first cells of a sheet, before its size is known: 200 rows and 26 columns.
const FIRST: &str = "A1:Z200";
const FIRST_CELLS: Cells = Cells {
    at: (0, 0),
    count: (200, 26),
};

/// So many readings of cells are known, and no more than so many of them are read again before something
/// leaves that needs the very version. If more would have to be, somebody is asked.
const KNOWN: usize = 12;
const LOOKED: usize = 4;
/// After so many versions that others have made meanwhile, somebody is asked.
const ROUNDS: u32 = 3;
/// So many saves are kept to compare a reading with, if none comes that has them.
const LANDED: usize = 64;

const TRASHED: &str = "This document is in Google’s trash.";
const CHANGED: &str = "Others have changed the document since you looked at it.";
const UNKNOWN: &str = "Nobody can tell from here whether what this reads is still as you saw it. Look at those cells again before you save this.";
const BUSY: &str = "Others are writing in this document all the time. Try again.";
const ODD: &str = "Google sent something odd. Try again.";
const CANT_EDIT: &str = "This document can’t be changed here.";
const READ_ONLY: &str = "You can still read this document, but not change it any more.";
const NO_TAB: &str = "This tab isn’t in the document any more.";
const UNDECIDED: &str =
    "Something that you wrote in a Google document waits for you. Open it to look at it.";

/// Some cells of a sheet, counted from zero: the first row and column, and how many of both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cells {
    pub at: (u32, u32),
    pub count: (u32, u32),
}

/// All of a document at once, to look at.
#[derive(Default)]
struct All {
    here: Option<view::Overview>,
    /// One that is on its way. It takes the place of the other as a whole.
    next: Option<view::Overview>,
    /// As that of a [`Doc`].
    round: u64,
    problem: Option<String>,
}

/// Cells of a sheet as somebody had them on screen.
#[derive(Clone)]
struct Known {
    revision: String,
    tab: String,
    cells: Cells,
    tabs: Vec<GoogleTab>,
    content: Arc<Content>,
    /// How many saves had landed before it was asked for. Those after it can be in it or not.
    from: usize,
}

impl Known {
    fn new(of: &GoogleContent, cells: Cells, from: usize) -> Self {
        Self {
            revision: of.revision.clone(),
            tab: of.tab.clone(),
            cells,
            tabs: of.tabs.clone(),
            content: Arc::new(of.content.clone()),
            from,
        }
    }

    fn question(&self, doc: &Id) -> Option<ReadGoogle> {
        let own = self.tabs.iter().find(|tab| tab.id == self.tab);
        let Cells { at, count } = self.cells;
        view::cells(doc, &self.tab, at, count, own?.size?)
    }

    /// The cells that were really asked for: a sheet can end before, or have too many at once.
    fn seen(&self, doc: &Id) -> Option<Seen> {
        let own = self.tabs.iter().find(|tab| tab.id == self.tab);
        let (rows, columns) = own?.size?;
        Some(Seen {
            area: Area::named(&self.question(doc)?.range?)?,
            size: (rows as usize, columns as usize),
        })
    }

    /// Whether all that another one shows is in this one, too.
    fn covers(&self, other: &Self, doc: &Id) -> bool {
        let both = || self.seen(doc).zip(other.seen(doc));
        self.tab == other.tab
            && (self.cells == other.cells
                || both().is_some_and(|(own, other)| own.area.holds(&other.area)))
    }
}

/// The known cells are read once more, one part after the other.
struct Check {
    round: u64,
    /// What waits. If somebody types more meanwhile, other cells can count.
    of: Edits,
    left: Vec<Known>,
    /// Those that are read, as they were and as they are now.
    done: Vec<(Known, Known)>,
    /// The first of them, which mostly is what is on screen.
    first: Option<(Cells, GoogleContent)>,
}

/// An open Google document.
///
/// **What waits behind a save** was made for what is on screen. If Google can't prove that nobody
/// else was there meanwhile, the document is read again quietly. What waits goes on from the new
/// version only if that is the old one with what was saved from here. Otherwise somebody is asked.
pub struct Doc {
    id: Id,
    views: u32,
    opened: Option<OpenedGoogle>,
    fresh: Fresh,
    /// The tab that somebody chose.
    tab: Option<String>,
    /// Another reading has another number, also after the document was closed. An answer to an
    /// older one doesn't count.
    round: u64,
    /// The last one that is here as a whole.
    reading: Option<view::Google>,
    /// One that is on its way. It takes the place of the other as a whole.
    next: Option<view::Google>,
    /// The cells of a sheet that are in view, and which those are.
    cells: Option<GoogleContent>,
    shown: Cells,
    /// Those that were asked for last.
    asked: Cells,
    problem: Option<String>,
    /// The server didn't take a change, and how the document reads since then isn't here yet.
    behind: bool,
    all: All,
    session: Option<Session>,
    /// What each revision has become by a save from here alone.
    own: BTreeMap<String, String>,
    /// What was saved from here and isn't in every reading that counts. The reading that is here can
    /// lack it from this one on, and so can the one that is on its way. Nothing if there is none, or
    /// too much was saved since.
    landed: Vec<Edits>,
    read_from: Option<usize>,
    next_from: Option<usize>,
    known: Vec<Known>,
    /// Sheets and cells in them that somebody has seen, and that nobody here can compare any more.
    forgotten: Vec<(String, Area)>,
    /// The revision that was on screen when the first thing that isn't saved was typed.
    since: Option<String>,
    /// The version that was read again, and has nothing new in it.
    checked: Option<String>,
    /// The saving has stopped, and only a new reading says whether somebody has to look at it.
    quiet: bool,
    check: Option<Check>,
    rounds: u32,
    /// So often in a row that reading has failed, and when to try again.
    failed: u32,
    again_at: Option<u64>,
    leaves: Option<u64>,
    /// The version of the draft that has what leaves next. It has to be on the disk first.
    needs: u64,
    /// Google's side says that it is gone, as an answer to an edit. A look says whether it is.
    doubt: bool,
    /// The device has been asked for the draft, and hasn't answered.
    loading: bool,
    /// It has answered, and can't read it. As for a [`Sheet`](crate::Sheet).
    unknown: bool,
    /// It was gone before that, and why.
    late: Option<String>,
    /// So often the device is still asked for the draft then.
    tries: Option<u32>,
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

    /// Of a document or a presentation. While the first one arrives, what is there of it.
    fn seen(&self) -> Option<&view::Seen> {
        self.reading.as_ref().or(self.next.as_ref())?.seen()
    }

    /// What is there of the tab that is shown.
    pub fn content(&self) -> Option<&Content> {
        match &self.cells {
            Some(cells) => Some(&cells.content),
            None => Some(&self.seen()?.content),
        }
    }

    /// Whether that is all of it, or all cells of [`cells`](Self::cells).
    pub fn is_whole(&self) -> bool {
        self.cells.is_some() || self.reading.is_some()
    }

    /// Which cells are in [`content`](Self::content), if it is a sheet, and how large that is.
    pub fn cells(&self) -> Option<(Cells, (u32, u32))> {
        let cells = self.cells.as_ref()?;
        let own = cells.tabs.iter().find(|tab| tab.id == cells.tab);
        Some((self.shown, own?.size?))
    }

    pub fn tabs(&self) -> &[GoogleTab] {
        match &self.cells {
            Some(cells) => &cells.tabs,
            None => self.seen().map(|it| it.tabs.as_slice()).unwrap_or_default(),
        }
    }

    /// The tab that is shown.
    pub fn tab(&self) -> Option<&str> {
        match &self.cells {
            Some(cells) => Some(&cells.tab),
            None => Some(&self.seen()?.tab),
        }
    }

    /// Not before it is known what was typed here before a restart: something new would take its
    /// place.
    pub fn can_edit(&self) -> bool {
        let may = match &self.cells {
            Some(cells) => cells.can_edit,
            None => self.seen().is_some_and(|seen| seen.can_edit),
        };
        may && !self.loading && !self.unknown
    }

    /// The device can't read what was typed here before, as for
    /// [`Sheet::is_unknown`](crate::Sheet::is_unknown). Offer
    /// [`Drive::start_doc_without_draft`](crate::Drive::start_doc_without_draft).
    pub fn is_unknown(&self) -> bool {
        self.unknown
    }

    /// Google's name for what is shown. Another one doesn't always read differently.
    pub fn revision(&self) -> Option<&str> {
        match &self.cells {
            Some(cells) => Some(&cells.revision),
            None => Some(&self.seen()?.revision),
        }
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The document as a whole, as far as somebody has asked for it.
    pub fn overview(&self) -> Option<&view::Overview> {
        self.all.here.as_ref()
    }

    /// Whether a newer one is on its way, and why it didn't come.
    pub fn overview_state(&self) -> (bool, Option<&str>) {
        (self.all.next.is_some(), self.all.problem.as_deref())
    }

    /// Whether the document has changed since [`overview`](Self::overview) was written.
    pub fn is_overview_old(&self) -> bool {
        let shown = self.overview().and_then(view::Overview::modified_at);
        let now = self.opened.as_ref().map(|it| it.file.modified_at);
        shown.zip(now).is_some_and(|(shown, now)| shown < now)
    }

    pub fn saving(&self) -> State {
        let state = self.session.as_ref().map_or(State::Saved, Session::state);
        match state {
            State::Unsaved | State::Stopped if self.failed > 0 => {
                State::Waiting(self.again_at.unwrap_or(0))
            }
            State::Stopped if self.quiet => State::Unsaved,
            state => state,
        }
    }

    /// Nothing while the document is still read again to see whether anybody has to decide.
    pub fn stop(&self) -> Option<&Stop> {
        self.session.as_ref()?.stop().filter(|_| !self.quiet)
    }

    /// Whether what is shown can be compared with what was typed: it was read after the saving
    /// stopped, and is the tab that was typed into. The steps of a sheet name theirs.
    pub fn is_beside(&self) -> bool {
        let tab = match self.session.as_ref().map(Session::target) {
            Some(Target::Google { tab, .. }) => tab.as_deref(),
            _ => None,
        };
        let same = tab.is_none_or(|tab| self.tab() == Some(tab));
        self.stop().is_some() && !self.behind && self.is_whole() && same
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

    /// Something waits here for somebody, or for Google.
    fn is_open(&self) -> bool {
        self.session.as_ref().is_some_and(|it| it.draft().is_some())
    }

    /// Gives the version of what is written down.
    fn write_down(&self, hub: &mut Hub) -> u64 {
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
        self.round = hub.number();
        self.next_from = Some(self.landed.len());
        let (doc, round) = (self.id.clone(), self.round);
        self.problem = None;
        if self.is_sheet() {
            // Whoever looks at the end of a sheet stays there.
            let question = self.ask_cells(self.asked).unwrap_or_else(|| {
                self.asked = FIRST_CELLS;
                ReadGoogle {
                    google: doc.clone(),
                    tab: self.tab.clone(),
                    range: Some(FIRST.into()),
                    revision: None,
                    part: 0,
                }
            });
            hub.send(question, Asked::Cells { doc, round });
            return;
        }
        let reading = view::Google::new(doc.clone(), self.tab.clone());
        if let Some(question) = reading.next() {
            hub.send(question, Asked::ReadDoc { doc, round });
        }
        self.next = Some(reading);
    }

    /// Nothing if none of them is in the sheet.
    fn ask_cells(&self, cells: Cells) -> Option<ReadGoogle> {
        let (_, size) = self.cells()?;
        view::cells(&self.id, self.tab()?, cells.at, cells.count, size)
    }

    fn look(&mut self, hub: &mut Hub) {
        if hub.is_online() && !std::mem::replace(&mut self.looking, true) {
            let google = self.id.clone();
            hub.send(OpenGoogle { google }, Asked::OpenDoc(self.id.clone()));
        }
    }
}

/// It is no stream of the server's. The device keeps what was typed under this name.
pub(crate) fn stream(doc: &Id) -> String {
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
        self.open
            .values()
            // One from before the restart counts until its draft has been read.
            .filter(|doc| doc.is_open() || doc.unknown || (doc.views == 0 && doc.loading))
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
                next: None,
                cells: None,
                shown: FIRST_CELLS,
                asked: FIRST_CELLS,
                problem: None,
                behind: false,
                all: All::default(),
                session: None,
                own: BTreeMap::new(),
                landed: vec![],
                read_from: None,
                next_from: None,
                known: vec![],
                forgotten: vec![],
                since: None,
                checked: None,
                quiet: false,
                check: None,
                rounds: 0,
                failed: 0,
                again_at: None,
                leaves: None,
                needs: 0,
                doubt: false,
                loading: true,
                unknown: false,
                late: None,
                tries: None,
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
            if doc.views == 0 {
                doc.all = All::default();
                doc.leaves = doc.leaves.map(|_| 0);
            }
        }
        self.sweep(id);
    }

    fn sweep(&mut self, id: &Id) {
        let over = |doc: &Doc| doc.views == 0 && !doc.loading && !doc.unknown && !doc.is_open();
        if self.open.get(id).is_some_and(over) {
            self.open.remove(id);
        }
    }

    /// Somebody goes on without what may be there.
    pub fn start_without(&mut self, hub: &mut Hub, id: &Id) {
        if let Some(doc) = self.open.get_mut(id).filter(|doc| doc.unknown) {
            doc.unknown = false;
            hub.give_up(doc.slot());
            hub.say(Say::Doc(id.clone()));
            if let Some(why) = doc.late.take() {
                return self.gone(hub, id, &why);
            }
            self.sweep(id);
        }
    }

    pub fn loaded(&mut self, hub: &mut Hub, slot: &Slot, text: Option<&str>, now: Now) {
        let id = slot.stream.strip_prefix("google:").and_then(Id::new);
        let Some(doc) = id.as_ref().and_then(|id| self.open.get_mut(id)) else {
            return;
        };
        doc.loading = false;
        hub.say(Say::Doc(doc.id.clone()));
        let draft = recalled(text);
        doc.unknown = doc.session.is_none() && draft.is_err();
        if doc.unknown {
            hub.unread(Some(slot.clone()), now);
            doc.tries = doc.tries.map(|tries| tries.saturating_sub(1));
        } else {
            hub.was_read(&Some(slot.clone()));
        }
        if doc.session.is_none()
            && let Ok(Some(draft)) = draft
        {
            let session = Session::restore(draft);
            if session.stop().is_some() && doc.views == 0 {
                hub.tell(UNDECIDED);
            }
            doc.session = Some(session);
            doc.leaves = Some(now.ticks);
        }
        let (id, late) = (doc.id.clone(), doc.late.take());
        if let Some(why) = late {
            return self.gone(hub, &id, &why);
        }
        self.sweep(&id);
    }

    pub fn show_tab(&mut self, hub: &mut Hub, id: &Id, tab: String) {
        if let Some(doc) = self.open.get_mut(id) {
            doc.tab = Some(tab);
            (doc.reading, doc.next, doc.cells) = (None, None, None);
            doc.read_from = None;
            // A sheet is compared by the cells that are known, and the tab of a document can't be.
            doc.quiet &= !doc.known.is_empty();
            doc.read(hub);
            hub.say(Say::Doc(id.clone()));
        }
    }

    /// Somebody scrolls to these cells of the sheet that is shown.
    pub fn show_cells(&mut self, hub: &mut Hub, id: &Id, at: (u32, u32), count: (u32, u32)) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        let cells = Cells { at, count };
        if let Some(question) = doc.ask_cells(cells) {
            doc.asked = cells;
            doc.round = hub.number();
            doc.next_from = Some(doc.landed.len());
            let asked = Asked::Cells {
                doc: id.clone(),
                round: doc.round,
            };
            hub.send(question, asked);
        }
    }

    /// Reads all of it, unless that is on its way.
    pub fn show_all(&mut self, hub: &mut Hub, id: &Id) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        if doc.all.next.is_some() || doc.fresh.is_gone() || !hub.is_online() {
            return;
        }
        let reading = view::Overview::new(id.clone());
        doc.all.round = hub.number();
        doc.all.problem = None;
        if let Some(question) = reading.next() {
            let (doc, round) = (id.clone(), doc.all.round);
            hub.send(question, Asked::Overview { doc, round });
        }
        doc.all.next = Some(reading);
        hub.say(Say::Doc(id.clone()));
    }

    pub fn overview(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        round: u64,
        answer: Result<GoogleView, Failure>,
    ) {
        let Some(doc) = self.open.get_mut(id).filter(|doc| doc.all.round == round) else {
            return;
        };
        let Some(mut reading) = doc.all.next.take() else {
            return;
        };
        match answer.map(|part| reading.take(part)) {
            Ok(Ok(Step::Done)) => doc.all.here = Some(reading),
            Ok(Ok(Step::More | Step::Again)) => match reading.next() {
                Some(question) => {
                    doc.all.next = Some(reading);
                    let doc = id.clone();
                    hub.send(question, Asked::Overview { doc, round });
                }
                None => doc.all.problem = Some(BUSY.into()),
            },
            Ok(Err(_)) => doc.all.problem = Some(ODD.into()),
            Err(why) if is_gone(&why) => {
                // A look says whether it is.
                doc.all.problem = Some(refusal(&why));
                doc.looking = false;
                doc.look(hub);
            }
            Err(why) => doc.all.problem = Some(refusal(&why)),
        }
        hub.say(Say::Doc(id.clone()));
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
                if std::mem::take(&mut doc.doubt)
                    && let Some(session) = &mut doc.session
                {
                    session.is_there(READ_ONLY.into());
                    doc.write_down(hub);
                    if doc.views == 0 {
                        hub.tell(UNDECIDED);
                    }
                }
                let old = doc.opened.as_ref().map(|it| it.file.modified_at);
                let newer = old != Some(opened.file.modified_at);
                doc.problem = opened.trashed.then(|| TRASHED.to_owned());
                doc.opened = Some(opened);
                doc.fresh = Fresh::Now;
                (doc.late, doc.tries) = (None, None);
                // Whoever types here hears of others' changes with the answer. Whoever compares
                // what they typed needs the newest one.
                let waits = doc.unsaved().is_none() || doc.stop().is_some();
                if doc.views > 0 && !doc.quiet && (doc.behind || newer && waits) {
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
        round: u64,
        answer: Result<GoogleContent, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id).filter(|doc| doc.round == round) else {
            return;
        };
        let Some(reading) = &mut doc.next else {
            return;
        };
        match answer.map(|part| reading.take(part)) {
            Ok(Ok(Step::More | Step::Again)) => match reading.next() {
                Some(question) => {
                    let doc = id.clone();
                    hub.send(question, Asked::ReadDoc { doc, round });
                }
                None => doc.unread_yet(hub, BUSY, now),
            },
            Ok(Ok(Step::Done)) => {
                let old = std::mem::replace(&mut doc.reading, doc.next.take());
                let from = std::mem::replace(&mut doc.read_from, doc.next_from.take());
                if std::mem::take(&mut doc.quiet) {
                    doc.settle(hub, old.as_ref(), from, now);
                }
                doc.arrived(hub);
            }
            Ok(Err(_)) => doc.unread_yet(hub, ODD, now),
            Err(why) if doc.quiet => doc.not_read(hub, &why, now),
            Err(why) => doc.unread(hub, &why, now),
        }
        hub.say(Say::Doc(id.clone()));
        self.pump(hub, now);
    }

    pub fn cells(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        round: u64,
        answer: Result<GoogleContent, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id).filter(|doc| doc.round == round) else {
            return;
        };
        match answer {
            Ok(cells) => {
                if let Some(from) = doc.next_from.take() {
                    doc.know(&cells, doc.asked, from);
                }
                (doc.cells, doc.shown) = (Some(cells), doc.asked);
                doc.arrived(hub);
            }
            Err(why) => doc.unread(hub, &why, now),
        }
        hub.say(Say::Doc(id.clone()));
    }

    /// Known cells that were read once more.
    pub fn known(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        round: u64,
        answer: Result<GoogleContent, Failure>,
        now: Now,
    ) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        let Some(check) = doc.check.take_if(|check| check.round == round) else {
            return;
        };
        match answer {
            Ok(cells) => doc.compared(hub, check, cells, now),
            Err(why) => doc.not_read(hub, &why, now),
        }
        hub.say(Say::Doc(id.clone()));
        self.pump(hub, now);
    }

    /// `seen` is the revision that they had on screen, and `tab` the tab of a Google Doc. Another
    /// view can have gone on to another one, where the same words can stand in the same place.
    pub fn edit(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        seen: &str,
        tab: Option<&str>,
        edits: Edits,
        now: Now,
    ) -> Result<(), String> {
        let doc = self.open.get_mut(id).ok_or(CANT_EDIT)?;
        if doc.loading || doc.unknown {
            let why = if doc.unknown {
                UNREADABLE
            } else {
                STILL_READING
            };
            return Err(why.into());
        }
        if !doc.can_edit() {
            return Err(CANT_EDIT.into());
        }
        if let Some(why) = waits(doc.unsaved().as_ref(), &edits) {
            return Err(why.into());
        }
        let revision = doc.became(seen);
        if doc.unsaved().is_none() {
            doc.since = Some(seen.to_owned());
        }
        let of_doc = doc.opened.as_ref().map(|it| it.file.kind) == Some(GoogleKind::Document);
        // Steps of a spreadsheet name their sheet.
        let tab = tab.or(doc.tab()).filter(|_| of_doc).map(str::to_owned);
        if let Some(tab) = &tab
            && !doc.tabs().iter().any(|own| own.id == *tab)
        {
            return Err(NO_TAB.into());
        }
        let target = Target::Google {
            google: id.clone(),
            revision,
            tab,
        };
        let session = doc
            .session
            .get_or_insert_with(|| Session::new(target.clone()));
        let others = match (session.target(), &target) {
            (Target::Google { tab: old, .. }, Target::Google { tab: new, .. }) => old != new,
            _ => true,
        };
        if session.draft().is_none() && session.stop().is_none() {
            if others || session.target() != &target {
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
        let old = revision_of(session);
        // Whoever has the revision before it on screen has other places than this one.
        let moves = session.unsaved().as_ref().is_some_and(is_structure);
        let batch = session.sent().cloned();
        let effect = match &answer {
            Ok(edited) => session.answered_google(Ok(edited.clone()), now.ticks),
            Err(why) => session.answered_google(Err(Some(why)), now.ticks),
        };
        let gone = session.stop() == Some(&Stop::Gone);
        let stopped = session.stop().is_some();
        let new = revision_of(session);
        if let (Ok(EditedGoogle::Saved { .. }), Some(batch)) = (&answer, batch) {
            if is_structure(&batch) {
                // What was read before has other places.
                doc.forget(|_| true);
            }
            doc.landed.push(batch);
            doc.let_go();
        }
        // Nothing but this person's own changes lies between the two, as far as Google says.
        if let (Effect::Saved { .. }, Some(old), Some(new)) = (effect, old, new)
            && !moves
        {
            doc.becomes(&old, &new);
        }
        let quiet = stopped && !gone && doc.can_compare();
        doc.write_down(hub);
        match effect {
            Effect::Stopped if quiet => {
                doc.quiet = true;
                doc.rounds += 1;
                doc.next = None;
            }
            Effect::Saved { .. } => {
                doc.rounds = 0;
                doc.leaves = Some(now.ticks);
                // What was read before doesn't have it, and another view would show that.
                if doc.views > 0 && doc.unsaved().is_none() {
                    doc.read(hub);
                }
            }
            Effect::Later(at) => {
                doc.leaves = Some(at);
                hub.wake(at);
            }
            Effect::SignIn => {}
            // Nothing goes before that is certain.
            Effect::Stopped if gone => {
                doc.doubt = true;
                doc.looking = false;
                doc.look(hub);
            }
            // How it is now belongs beside what was typed.
            Effect::Stopped => {
                doc.behind = true;
                doc.read(hub);
            }
        }
        if doc.views == 0 && stopped && !gone && !quiet {
            hub.tell(UNDECIDED);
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
        // They have seen this one.
        (doc.since, doc.checked, doc.rounds) = (Some(revision.clone()), None, 0);
        if let Some(session) = &mut doc.session {
            // What they still want belongs to its own tab, whichever is on screen.
            let tab = match session.target() {
                Target::Google { tab, .. } => tab.clone(),
                Target::File { .. } => None,
            };
            let target = Target::Google {
                google: id.clone(),
                revision,
                tab,
            };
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
            if doc.quiet {
                doc.read_first(hub, now);
                continue;
            }
            match doc.leaves {
                Some(at) if at > now.ticks => {
                    hub.wake(at);
                    continue;
                }
                Some(_) => {}
                None => continue,
            }
            if doc.needs_reading() {
                doc.read_first(hub, now);
                continue;
            }
            let (Some(session), Some(id)) = (&mut doc.session, hub.new_id()) else {
                hub.tell(NO_CHANCE);
                continue;
            };
            // First to the device, so that it is known after a restart that it may have arrived.
            if session.begin(|| id, epoch, now.ticks) {
                doc.needs = doc.write_down(hub);
            }
            if !hub.is_down(&doc.slot(), doc.needs) {
                continue;
            }
            let leaves = doc.session.as_mut();
            if let Some(Request::Google(edit)) = leaves.and_then(|it| it.leave(now.ticks)) {
                doc.leaves = None;
                hub.send(edit, Asked::EditDoc(doc.id.clone()));
                hub.say(Say::Doc(doc.id.clone()));
            }
        }
    }

    /// It disappears at once, also if the rest has to wait.
    pub fn hide(&mut self, hub: &mut Hub, id: &Id, why: &str) {
        if let Some(doc) = self.open.get_mut(id) {
            doc.fresh = Fresh::Gone(why.to_owned());
            (doc.reading, doc.next, doc.cells) = (None, None, None);
            (doc.all, doc.round, doc.check) = (All::default(), 0, None);
            hub.say(Say::Doc(id.clone()));
        }
    }

    pub fn ids(&self) -> Vec<Id> {
        self.open.keys().cloned().collect()
    }

    /// What this person typed and nobody has saved is offered to them, once it is here. If the
    /// device couldn't read it until now, it is asked a few times more.
    pub fn gone(&mut self, hub: &mut Hub, id: &Id, why: &str) {
        let Some(doc) = self.open.get_mut(id) else {
            return;
        };
        if (doc.loading || doc.unknown) && doc.tries != Some(0) {
            doc.late = Some(why.to_owned());
            if doc.tries.is_none() {
                doc.tries = Some(LAST_TRIES);
                hub.read_soon(&doc.slot());
                self.hide(hub, id, why);
            }
            return;
        }
        let text = doc.unsaved().map(|edits| typed(&edits));
        if text.as_ref().is_some_and(|text| text.trim().is_empty()) {
            hub.tell(UNSENT);
        }
        if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
            let name = doc.opened.as_ref().and_then(|it| it.file.name.clone());
            hub.rescue(Rescued {
                file: id.clone(),
                name,
                text,
            });
        }
        if std::mem::take(&mut doc.unknown) {
            hub.tell(PERHAPS_LOST);
        }
        hub.purge(vec![stream(id)]);
        (doc.opened, doc.cells) = (None, None);
        (doc.reading, doc.next) = (None, None);
        (doc.session, doc.leaves, doc.look_at) = (None, None, None);
        // An answer that is still on its way belongs to nothing.
        (doc.all, doc.round, doc.check) = (All::default(), 0, None);
        (doc.quiet, doc.known, doc.forgotten) = (false, vec![], vec![]);
        doc.fresh = Fresh::Gone(why.to_owned());
        doc.tries = None;
        hub.say(Say::Doc(id.clone()));
        self.sweep(id);
    }

    /// Those that are gone, and that a view still shows.
    pub fn missed(&self) -> impl Iterator<Item = Gone> {
        let missed = |doc: &&Doc| doc.views > 0 && doc.fresh.is_gone() && doc.late.is_none();
        let all = self.open.values().filter(missed);
        all.map(|doc| Gone::Doc(doc.id.clone()))
    }

    /// Access is back.
    pub fn back(&mut self, hub: &mut Hub, id: &Id) {
        if let Some(doc) = self.open.get_mut(id).filter(|doc| doc.fresh.is_gone()) {
            (doc.fresh, doc.looking, doc.problem) = (Fresh::Loading, false, None);
            doc.look(hub);
            hub.say(Say::Doc(id.clone()));
        }
    }

    pub fn all_gone(&mut self, hub: &mut Hub, why: &str) {
        for id in self.ids() {
            self.gone(hub, &id, why);
        }
    }

    pub fn online(&mut self, hub: &mut Hub, now: Now) {
        for doc in self.open.values_mut() {
            doc.looking = false;
            // Nobody answers any more what was asked over the old connection.
            (doc.check, doc.failed, doc.again_at) = (None, 0, None);
            if doc.quiet {
                doc.next = None;
            }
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

/// It can be on a sheet that they don't look at now.
fn others_changed(tab: &str) -> String {
    format!("Others have changed “{tab}” since you looked at it.")
}

fn revision_of(session: &Session) -> Option<String> {
    match session.target() {
        Target::Google { revision, .. } => Some(revision.clone()),
        Target::File { .. } => None,
    }
}

impl Doc {
    /// What this revision has become by what was saved here alone.
    fn became(&self, seen: &str) -> String {
        let mut now = seen;
        // No revision comes twice, but these are Google's names.
        for _ in 0..self.own.len() {
            match self.own.get(now) {
                Some(next) => now = next,
                None => break,
            }
        }
        now.to_owned()
    }

    /// `to` is what this revision has become, and all that was the same as it.
    fn becomes(&mut self, from: &str, to: &str) {
        let last = self.became(from);
        if last != to {
            // Google can call it as it did before, and then that is the newest one again.
            self.own.remove(to);
            self.own.insert(last, to.to_owned());
        }
    }

    /// Keeps cells that somebody sees now, or has seen.
    fn know(&mut self, cells: &GoogleContent, at: Cells, from: usize) {
        let new = Known::new(cells, at, from);
        let mut before = self.known.iter().rev();
        let before = before.find(|old| old.tab == new.tab && old.cells == at);
        // As long as nothing new is seen, what was read elsewhere before still counts.
        let same = before.filter(|old| self.has_only_mine(old, cells));
        if let Some(old) = same.map(|old| old.revision.clone()) {
            self.becomes(&old, &new.revision);
        }
        if self.known.len() >= KNOWN {
            self.make_room();
        }
        if let Some(seen) = new.seen(&self.id) {
            let is_here = |(tab, area): &(String, Area)| *tab == new.tab && seen.area.holds(area);
            self.forgotten.retain(|own| !is_here(own));
        }
        self.known.push(new);
    }

    /// Lets go of a reading. One that a later one shows as well isn't missed.
    fn make_room(&mut self) {
        let (known, id) = (&self.known, &self.id);
        let is_old = |at: &usize| {
            let mut later = known[at + 1..].iter();
            later.any(|own| own.covers(&known[*at], id))
        };
        match (0..known.len()).find(is_old) {
            Some(at) => drop(self.known.remove(at)),
            None => {
                let mut first = true;
                self.forget(|_| std::mem::take(&mut first));
            }
        }
    }

    /// These readings can't be compared any more. What was seen in them is remembered: **what somebody has
    /// looked at never counts as if they hadn't.**
    fn forget(&mut self, goes: impl FnMut(&Known) -> bool) {
        let all = std::mem::take(&mut self.known).into_iter();
        let (gone, kept): (Vec<Known>, Vec<Known>) = all.partition(goes);
        self.known = kept;
        for known in gone {
            let Some(seen) = known.seen(&self.id) else {
                continue;
            };
            let own = (known.tab, seen.area);
            if !self.forgotten.contains(&own) {
                self.forgotten.push(own);
            }
        }
    }

    /// Lets go of what every reading that counts has in it. After too many saves without a new one
    /// nothing is compared any more, and if something isn't certain, somebody is asked.
    fn let_go(&mut self) {
        if self.check.is_some() {
            return;
        }
        if let Some(from @ 1..) = self.landed.len().checked_sub(LANDED) {
            self.read_from = self.read_from.filter(|own| *own >= from);
            self.next_from = self.next_from.filter(|own| *own >= from);
            self.forget(|known| known.from < from);
        }
        let known = self.known.iter().map(|known| known.from);
        let others = [self.read_from, self.next_from].into_iter().flatten();
        let oldest = known.chain(others).min().unwrap_or(self.landed.len());
        self.landed.drain(..oldest);
        for known in &mut self.known {
            known.from -= oldest;
        }
        let others = [&mut self.read_from, &mut self.next_from];
        for from in others.into_iter().flatten() {
            *from -= oldest;
        }
    }

    #[cfg(test)]
    pub(crate) fn landed(&self) -> usize {
        self.landed.len()
    }

    /// Whether these cells are as they were, but for what was saved from here.
    fn has_only_mine(&self, old: &Known, new: &GoogleContent) -> bool {
        let (mine, seen) = (self.mine_since(old), old.seen(&self.id));
        let (before, now) = (&old.content, &new.content);
        old.tabs == new.tabs && is_only_mine(before, now, &old.tab, mine, seen.as_ref())
    }

    /// What was saved from here and isn't in this reading.
    fn mine_since(&self, known: &Known) -> &[Edits] {
        self.landed.get(known.from..).unwrap_or_default()
    }

    /// All that somebody has seen of a spreadsheet, each part once: as it was when they typed what waits,
    /// which is said of it, and otherwise as they have last seen it.
    fn views(&self) -> Vec<(&Known, bool)> {
        let Some(since) = &self.since else {
            return vec![];
        };
        let newest = self.became(since);
        let mut all: Vec<(&Known, bool)> = vec![];
        for wanted in [true, false] {
            for known in self.known.iter().rev() {
                let is_then = self.became(&known.revision) == newest;
                let is_there = all.iter().any(|(own, _)| own.covers(known, &self.id));
                if is_then == wanted && !is_there {
                    all.push((known, is_then));
                }
            }
        }
        all
    }

    /// What has to be read again before these steps can go to another version by themselves: the cells
    /// that they change, as whoever typed them had seen them, and all that their formulas read. What is on
    /// screen comes first.
    ///
    /// **Nothing that somebody has seen is left out without a word.** If a formula reads more than is
    /// known here, or doesn't say what it reads, all that they have seen counts. `None` if not all of it
    /// can be compared: then somebody has to look.
    fn to_compare(&self, edits: &Edits) -> Option<Vec<Known>> {
        let needs = touches(edits)?;
        let views = self.views().into_iter();
        let views = views.map(|(known, is_then)| Some((known, is_then, known.seen(&self.id)?)));
        let views = views.collect::<Option<Vec<_>>>()?;
        // Google doesn't tell capitals apart there.
        let is_on = |tab: &str, sheet: &str| tab.to_lowercase() == sheet.to_lowercase();
        let mut wanted = BTreeSet::new();
        for own in &needs.writes {
            let here = views.iter().position(|(known, is_then, seen)| {
                *is_then && is_on(&known.tab, &own.sheet) && seen.shows(own)
            });
            wanted.insert(here?);
        }
        let mut needs_all = needs.reads.is_none();
        for (sheet, area) in needs.reads.iter().flatten() {
            let mut is_held = false;
            for (at, (known, _, seen)) in views.iter().enumerate() {
                if is_on(&known.tab, sheet) && seen.area.meets(area) {
                    is_held |= seen.holds(area);
                    wanted.insert(at);
                }
            }
            needs_all |= !is_held;
        }
        if needs_all {
            if !self.forgotten.is_empty() {
                return None;
            }
            wanted.extend(0..views.len());
        }
        if wanted.is_empty() || wanted.len() > LOOKED {
            return None;
        }
        let mut all: Vec<Known> = wanted.iter().map(|at| views[*at].0.clone()).collect();
        let is_shown =
            |known: &Known| Some(known.tab.as_str()) == self.tab() && known.cells == self.asked;
        all.sort_by_key(|known| !is_shown(known));
        Some(all)
    }

    /// What leaves next is only for the very version that somebody has read, and that isn't the one
    /// that it would go to. **Or it reads a part that they have seen in an older one:** the server would take
    /// it for the newest then, and nobody has looked whether that part still is the same. After a restart
    /// nobody knows what they had read: then the server says it.
    fn needs_reading(&self) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let waiting = session.unsaved().filter(needs_version);
        let Some(edits) = waiting.filter(|_| session.sent().is_none()) else {
            return false;
        };
        if session.state() != State::Unsaved || self.since.is_none() {
            return false;
        }
        let goes_to = revision_of(session);
        let is_new = goes_to != self.since && goes_to != self.checked;
        let is_older = |known: &Known| Some(&known.revision) != goes_to.as_ref();
        let parts = || self.to_compare(&edits).unwrap_or_default();
        is_new || parts().iter().any(is_older)
    }

    /// Whether a new reading can say that nobody has to look at what has stopped.
    fn can_compare(&self) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let Some(unsaved) = session.unsaved().filter(|_| self.rounds < ROUNDS) else {
            return false;
        };
        if is_structure(&unsaved) {
            // It takes along what no reading here shows.
            return false;
        }
        let stops = match session.stop() {
            Some(Stop::Read { review }) => review.is_empty(),
            Some(Stop::Moved { .. }) => needs_version(&unsaved),
            _ => false,
        };
        let is_here = match (&unsaved, session.target()) {
            (Edits::Workbook(_), _) => self.to_compare(&unsaved).is_some(),
            // Steps count slides and boxes, and two that look the same can have changed places. Neither
            // that nor a colour of the theme is in what is read here. Google has proved it if nobody else
            // was there, so somebody was.
            (Edits::Deck(_), _) => false,
            (_, Target::Google { tab, .. }) => {
                let same = tab.as_deref().is_none_or(|tab| self.tab() == Some(tab));
                self.read_from.is_some() && self.reading.is_some() && same
            }
            _ => false,
        };
        stops && is_here
    }

    /// Reads the document again before anything leaves. Whoever looks at it sees nothing of that.
    fn read_first(&mut self, hub: &mut Hub, now: Now) {
        if let Some(at) = self.again_at.filter(|at| *at > now.ticks) {
            return hub.wake(at);
        }
        if self.check.is_some() || self.quiet && self.next.is_some() {
            return;
        }
        self.again_at = None;
        if matches!(self.unsaved(), Some(Edits::Workbook(_))) {
            self.begin_check(hub);
        } else {
            self.read(hub);
        }
    }

    fn begin_check(&mut self, hub: &mut Hub) {
        let unsaved = self.unsaved();
        let of = unsaved.and_then(|edits| Some((self.to_compare(&edits)?, edits)));
        let Some((left, of)) = of else {
            return self.ask(hub, None, UNKNOWN);
        };
        self.check = Some(Check {
            round: hub.number(),
            of,
            left,
            done: vec![],
            first: None,
        });
        self.ask_known(hub);
    }

    fn ask_known(&self, hub: &mut Hub) {
        let Some(check) = &self.check else { return };
        let next = check.left.first();
        if let Some(question) = next.and_then(|known| known.question(&self.id)) {
            let (doc, round) = (self.id.clone(), check.round);
            hub.send(question, Asked::Known { doc, round });
        }
    }

    fn compared(&mut self, hub: &mut Hub, mut check: Check, cells: GoogleContent, now: Now) {
        (self.failed, self.problem) = (0, None);
        let is_other = |first: &(Cells, GoogleContent)| first.1.revision != cells.revision;
        if check.first.as_ref().is_some_and(is_other) {
            // Somebody has written while the parts were read.
            self.rounds += 1;
            return match self.rounds < ROUNDS {
                true => self.begin_check(hub),
                false => self.ask(hub, None, CHANGED),
            };
        }
        let old = check.left.remove(0);
        let same = cells.can_edit && self.has_only_mine(&old, &cells);
        let revision = cells.revision.clone();
        let new = Known::new(&cells, old.cells, self.landed.len());
        let first = check.first.take().unwrap_or((old.cells, cells));
        if !same {
            return self.ask(hub, Some(first), &others_changed(&old.tab));
        }
        check.done.push((old, new));
        if !check.left.is_empty() {
            check.first = Some(first);
            self.check = Some(check);
            return self.ask_known(hub);
        }
        let Check { of, done, .. } = check;
        if self.unsaved().as_ref() != Some(&of) {
            // Somebody has typed more, and that can be about other cells.
            return self.begin_check(hub);
        }
        let is_lost = done
            .iter()
            .find(|(old, new)| !self.is_kept(old, new, &of))
            .map(|(old, _)| others_changed(&old.tab));
        if let Some(others) = is_lost {
            return self.ask(hub, Some(first), &others);
        }
        // These have all that was saved until now, so nothing older counts of the same cells.
        let id = self.id.clone();
        let is_new = |known: &Known| !done.iter().any(|(_, new)| new.covers(known, &id));
        self.known.retain(is_new);
        self.known.extend(done.into_iter().map(|(_, new)| new));
        self.goes_on_from(hub, revision, now);
    }

    /// Whether what these steps take away is as it was.
    fn is_kept(&self, old: &Known, new: &Known, next: &Edits) -> bool {
        let both = (&*old.content, &*new.content);
        let seen = old.seen(&self.id);
        seen.is_some_and(|seen| is_kept(both, &old.tab, self.mine_since(old), next, &seen))
    }

    /// A document was read again. `old` is what was on screen, with all but the saves after `from`.
    fn settle(&mut self, hub: &mut Hub, old: Option<&view::Google>, from: Option<usize>, now: Now) {
        let both = old.and_then(view::Google::seen).zip(self.seen());
        let same = both.zip(from).is_some_and(|((old, new), from)| {
            let mine = self.landed.get(from..).unwrap_or_default();
            new.can_edit
                && (&old.tab, &old.tabs) == (&new.tab, &new.tabs)
                && is_only_mine(&old.content, &new.content, &old.tab, mine, None)
        });
        self.failed = 0;
        if let Some(revision) = self.revision().filter(|_| same).map(str::to_owned) {
            self.goes_on_from(hub, revision, now);
        } else if self.views == 0 {
            hub.tell(UNDECIDED);
        }
    }

    /// Nothing is new in this version. What waits, and what somebody types into a line that is still
    /// open, belongs to it from now on.
    fn goes_on_from(&mut self, hub: &mut Hub, revision: String, now: Now) {
        if let Some(since) = self.since.clone() {
            self.becomes(&since, &revision);
        }
        if let Some(session) = &mut self.session {
            session.belongs_to(revision.clone());
        }
        (self.checked, self.quiet) = (Some(revision), false);
        self.leaves.get_or_insert(now.ticks);
        self.write_down(hub);
    }

    /// Something is another, or nobody can say it. Whoever typed it looks at it as it is now. What they
    /// had seen before stays known: nobody has looked at the other sheets for them.
    fn ask(&mut self, hub: &mut Hub, now: Option<(Cells, GoogleContent)>, why: &str) {
        (self.quiet, self.failed, self.again_at) = (false, 0, None);
        if let Some(session) = &mut self.session {
            session.ask(why.into());
        }
        self.write_down(hub);
        let is_shown = |(at, cells): &(Cells, GoogleContent)| {
            *at == self.asked && Some(cells.tab.as_str()) == self.tab()
        };
        if let Some((at, cells)) = now.filter(is_shown) {
            // An older one can still be on its way.
            (self.round, self.next_from) = (hub.number(), None);
            self.know(&cells, at, self.landed.len());
            (self.cells, self.shown) = (Some(cells), at);
            self.arrived(hub);
        } else {
            self.behind = true;
            self.read(hub);
        }
        if self.views == 0 {
            hub.tell(UNDECIDED);
        }
    }

    /// It couldn't be read again. What waits stays, and it is tried again as with any save.
    fn not_read(&mut self, hub: &mut Hub, why: &Failure, now: Now) {
        self.problem = Some(refusal(why));
        self.next = None;
        match Trouble::of(Some(why)) {
            Trouble::Gone | Trouble::Moved(_) | Trouble::Refused(_) => {
                self.ask(hub, None, CHANGED);
                // It says whether the document is still there.
                self.looking = false;
                self.look(hub);
            }
            Trouble::Later(_) | Trouble::SignIn | Trouble::Epoch => {
                self.failed += 1;
                let at = again(self.failed, why.retry_after_ms, now.ticks);
                self.again_at = Some(at);
                hub.wake(at);
            }
        }
    }

    /// The answers didn't become one whole. It is tried again only if something waits for it.
    fn unread_yet(&mut self, hub: &mut Hub, why: &str, now: Now) {
        self.problem = Some(why.into());
        if self.quiet {
            self.next = None;
            self.failed += 1;
            let at = again(self.failed, None, now.ticks);
            self.again_at = Some(at);
            hub.wake(at);
        }
    }

    /// The tab is here as a whole.
    fn arrived(&mut self, hub: &mut Hub) {
        self.behind = false;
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
