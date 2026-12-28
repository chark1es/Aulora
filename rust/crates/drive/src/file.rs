//! Files that are open: what is known of each, what it holds, its pages, its versions, and what
//! someone types into it. All tabs and windows on one file share one [`Sheet`].

use std::collections::BTreeMap;

use aulora_api::{
    Failure, Id,
    documents::{Content, Edits},
    files::{
        Conflict, Conflicts, CopyOf, DriveLink, Edited, File, GetLink, Open, Opened, PageSource,
        PageText, Pages, Side, Version, Viewed,
    },
};
use aulora_client_edit::structure::{is_structure, waits};
use aulora_client_files::{
    conflict::Compared,
    history::Versions,
    pages::{self, Column},
    session::{Draft, Effect, Request, Session, State, Stop, Target},
    view::{Reading, Step},
    viewer::{Can, Pdf, Shown, Viewer, shown},
};
use serde_json::Value;

use crate::{
    Fresh, Now, Rescued, Say, Want,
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
const UNDECIDED: &str = "Changes that you made to a file aren’t saved yet. Open it to decide.";
const CANT_EDIT: &str = "This file can’t be changed here.";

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
    pages: Option<Column>,
    texts: BTreeMap<u32, PageText>,
    versions: Option<Versions>,
    versions_asked: bool,
    links: BTreeMap<Id, Option<DriveLink>>,
    session: Option<Session>,
    /// What each version has become by a save from here alone.
    own: BTreeMap<i64, i64>,
    leaves: Option<u64>,
    /// Charts in it show old numbers until Excel opens it.
    stale_charts: bool,
    opening: bool,
    /// Something is new, and nobody has asked yet.
    stale: bool,
    not_before: u64,
    /// The device has been asked for what it keeps, and hasn't answered.
    loading: u8,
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
            pages: None,
            texts: BTreeMap::new(),
            versions: None,
            versions_asked: false,
            links: BTreeMap::new(),
            session: None,
            own: BTreeMap::new(),
            leaves: None,
            stale_charts: false,
            opening: false,
            stale: true,
            not_before: 0,
            loading: 0,
        }
    }

    pub fn file(&self) -> Option<&File> {
        self.file.as_ref()
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// With what it is shown, and why it can't be changed. Nothing until the server or the
    /// device has said what it is.
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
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

    /// The pages of a PDF, once the server has said how large they are.
    pub fn pages(&self) -> Option<&Column> {
        self.pages.as_ref()
    }

    pub fn page_text(&self, page: u32) -> Option<&PageText> {
        self.texts.get(&page)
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
    /// Nobody here may see it any more.
    pub lost: bool,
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

    /// Files with something that isn't saved. They go on after a restart.
    pub fn edited(&self) -> Vec<Id> {
        let unsaved = |sheet: &&Sheet| {
            sheet
                .session
                .as_ref()
                .is_some_and(|it| it.draft().is_some())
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
            for name in [FILE_SLOT, CONTENT_SLOT, EDITS_SLOT] {
                hub.load(sheet.slot(name));
            }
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
        hub.load(sheet.slot(EDITS_SLOT));
        self.open.insert(id.clone(), sheet);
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
            sheet.views == 0 && sheet.loading == 0 && unsaved.is_none()
        });
        if over {
            self.open.remove(id);
        }
    }

    /// What the device had.
    pub fn loaded(&mut self, hub: &mut Hub, slot: &Slot, text: &str, now: Now) {
        let id = slot.stream.strip_prefix("file:").and_then(Id::new);
        let Some(sheet) = id.as_ref().and_then(|id| self.open.get_mut(id)) else {
            return;
        };
        sheet.loading = sheet.loading.saturating_sub(1);
        match slot.name {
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
                    sheet.shown = Some(shown(&opened, &hub.me, self.can));
                    sheet.file = Some(opened.file);
                }
            }
            CONTENT_SLOT if sheet.current.is_none() => {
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
            EDITS_SLOT if sheet.session.is_none() => {
                if let Ok(draft) = serde_json::from_str::<Draft>(text) {
                    sheet.session = Some(Session::restore(draft));
                    sheet.leaves = Some(now.ticks);
                }
            }
            _ => return,
        }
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
            } else if sheet.stale && !sheet.opening && sheet.views > 0 {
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
            Err(why) if is_gone(&why) => return self.gone(hub, id, &refusal(&why)),
            Err(why) => {
                sheet.stale = true;
                sheet.not_before = later(&why, now);
                hub.wake(sheet.not_before);
                return News::default();
            }
        };
        if opened.file.deleted_at.is_some() {
            return self.gone(hub, id, DELETED);
        }
        sheet.fresh = Fresh::Now;
        sheet.shown = Some(shown(&opened, &hub.me, can));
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

    pub fn paged(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        revision: i64,
        answer: Result<Pages, Failure>,
        now: Now,
    ) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        // Another version is there by now.
        if sheet
            .file
            .as_ref()
            .is_some_and(|file| file.revision != revision)
        {
            return;
        }
        let same = sheet.current == Some(revision);
        if let Some(pages) = sheet.pages.as_mut().filter(|_| same) {
            pages.renewed(answer.ok(), now.server);
        } else {
            match answer {
                Ok(new) => {
                    let of = PageSource::File {
                        file: id.clone(),
                        revision,
                    };
                    sheet.pages = Some(Column::new(of, new, now.server));
                    (sheet.current, sheet.texts) = (Some(revision), BTreeMap::new());
                }
                Err(why) => sheet.fail(revision, refusal(&why)),
            }
        }
        hub.say(Say::File(id.clone()));
    }

    /// The address of the pictures of pages has ended, or the server `refused` one.
    pub fn renew_pages(&mut self, hub: &mut Hub, id: &Id, refused: bool, now: Now) {
        let Some(sheet) = self.open.get_mut(id) else {
            return;
        };
        let question = sheet
            .pages
            .as_mut()
            .and_then(|it| it.renew(refused, now.server));
        if let Some(question) = question
            && let PageSource::File { revision, .. } = question.of
        {
            let file = id.clone();
            hub.send(question, Asked::Pages { file, revision });
        }
    }

    pub fn read_page(&mut self, hub: &mut Hub, id: &Id, page: u32) {
        let Some(sheet) = self.open.get(id) else {
            return;
        };
        if let (Some(pages), Some(revision)) = (&sheet.pages, sheet.current)
            && !sheet.texts.contains_key(&page)
        {
            let file = id.clone();
            let asked = Asked::PageText {
                file,
                revision,
                page,
            };
            hub.send(pages.text(page), asked);
        }
    }

    pub fn page_text(
        &mut self,
        hub: &mut Hub,
        id: &Id,
        (revision, page): (i64, u32),
        answer: Result<PageText, Failure>,
    ) {
        if let (Some(sheet), Ok(text)) = (self.open.get_mut(id), answer)
            && sheet.current == Some(revision)
        {
            sheet.texts.insert(page, text);
            hub.say(Say::File(id.clone()));
        }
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
        let sheet = self.open.get_mut(id).ok_or(NOT_HERE)?;
        let may = sheet.shown.as_ref().is_some_and(|shown| shown.edit);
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
                if let Some(revision) = sheet.current.filter(|_| whole && rests) {
                    sheet.read(hub, revision);
                }
            }
            (Effect::Later(at), _) => {
                sheet.leaves = Some(at);
                hub.wake(at);
            }
            (Effect::SignIn, _) => {}
            (Effect::Stopped, Some(Stop::Gone)) => {
                return self.gone(hub, id, "You can’t use this file any more.");
            }
            (Effect::Stopped, Some(Stop::Read { .. } | Stop::Conflict(_))) => {
                // What is on screen isn't what the server has any more.
                sheet.saved();
                sheet.stale = true;
            }
            (Effect::Stopped, _) => sheet.stale = true,
        }
        if sheet.views == 0 && sheet.stop().is_some() {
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
        session.resume(Target::File { file, base }, unsaved);
        sheet.leaves = Some(now.ticks);
        sheet.write_down(hub);
        hub.say(Say::File(id.clone()));
        self.pump(hub, now);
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
            hub.say(Say::File(id.clone()));
            self.pump(hub, now);
        }
        done
    }

    // When things end.

    /// Access has ended, or it is deleted. Nothing of it stays, except for the words that
    /// nobody received.
    pub fn gone(&mut self, hub: &mut Hub, id: &Id, why: &str) -> News {
        let Some(sheet) = self.open.get_mut(id) else {
            return News::default();
        };
        if let Some(edits) = sheet.unsaved() {
            let text = typed(&edits);
            if !text.is_empty() {
                let name = sheet.file.as_ref().and_then(|file| file.name.clone());
                hub.say(Say::Rescue(vec![Rescued {
                    file: id.clone(),
                    name,
                    text,
                }]));
            }
        }
        let views = sheet.views;
        *sheet = Sheet::new(id.clone());
        (sheet.views, sheet.stale) = (views, false);
        sheet.fresh = Fresh::Gone(why.to_owned());
        hub.purge(vec![stream(id)]);
        hub.say(Say::File(id.clone()));
        self.sweep(id);
        News {
            lost: true,
            ..News::default()
        }
    }

    /// A file came back, such as after somebody undid that it was deleted.
    pub fn back(&mut self, hub: &mut Hub, id: &Id, now: Now) {
        if let Some(sheet) = self.open.get_mut(id)
            && sheet.fresh.is_gone()
        {
            (sheet.fresh, sheet.stale) = (Fresh::Loading, true);
            hub.want(Want::Leave(stream(id)));
            hub.want(Want::Follow(stream(id)));
            self.pump(hub, now);
        }
    }

    pub fn all_gone(&mut self, hub: &mut Hub, why: &str) {
        let all: Vec<Id> = self.open.keys().cloned().collect();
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

impl Sheet {
    /// The version that this one has become by what was saved here alone. A screen that shows
    /// the old one with those changes in it shows the new one.
    fn became(&self, seen: i64) -> i64 {
        let mut now = seen;
        // Each save makes a larger number, so this ends.
        while let Some(next) = self.own.get(&now).filter(|next| **next > now) {
            now = *next;
        }
        now
    }

    /// Asks for what a view of the current version needs.
    fn follow(&mut self, hub: &mut Hub) {
        let (Some(file), Some(shown)) = (&self.file, &self.shown) else {
            return;
        };
        let (revision, viewer) = (file.revision, shown.viewer);
        let unsaved = self.session.as_ref().is_some_and(|it| {
            // After a stop somebody has to see how the file is now.
            it.draft().is_some() && it.stop().is_none()
        });
        // Whoever types has the newer text on screen, and the server puts both together.
        if self.current == Some(revision) || unsaved {
            return;
        }
        match viewer {
            Viewer::Pages(Pdf::Server) => {
                let file = self.id.clone();
                let of = PageSource::File {
                    file: file.clone(),
                    revision,
                };
                let question = pages::ask(of);
                hub.send(question, Asked::Pages { file, revision });
            }
            _ if self.has_content() => self.read(hub, revision),
            // The view loads the bytes itself.
            _ => self.current = Some(revision),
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
        }
        if !first {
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

    fn write_down(&self, hub: &mut Hub) {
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
        if let Some(Request::File(edit)) = session.next(|| id, epoch, now.ticks) {
            self.leaves = None;
            // First to the device, so that it is known after a restart that it may have arrived.
            self.write_down(hub);
            hub.send(edit, Asked::Edit(self.id.clone()));
            hub.say(Say::File(self.id.clone()));
        }
    }
}
