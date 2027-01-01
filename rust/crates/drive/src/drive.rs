//! All files of one account. It passes on what happened to the parts that it is about, and lets
//! each of them know what another has learned.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Bytes, Chance};
use aulora_api::{
    Failure, Id,
    access::Channel,
    documents::Edits,
    files::{
        CopyDrawn, Decision, File, FilePlace, Format, LinkStep, New, Opened, OpenedGoogle, Page,
        Person, Picked, Resolve, Restore, Shelf, Side,
    },
};
use aulora_api_client::{Link as Connected, News};
use aulora_client_files::{
    conflict::{Compared, name_beside},
    save::Work,
    shelf::{Entry, entries},
    steps::Go,
    viewer::Can,
};
use aulora_storage::MAX_DRAFT;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Batch, Change, Doc, Going, Google, Leaving, List, Now, Out, Read, Rescued, Say, Search, Sheet,
    Source, To, Want,
    back::{Backs, Gone},
    changes::Changes,
    docs::Docs,
    file::{EDITS_SLOT, News as Learned, PutOver, Sheets},
    google,
    hub::{Acted, Asked, Hub, NO_CHANCE, OFFLINE, parsed},
    keeper::{Back, Came as Kept, Job, Slot, WORK, Work as Stored},
    keeps::{self, Keeps},
    lists::Lists,
    loads::{self, Loads},
    passing::{Passing, Passings},
    refers::{Referred, Refers},
    saves::{Came, Save, Saves, work},
    search::Searches,
    telling::{Ask, Take, others_read_file},
    uploads::{self, Uploads},
    words::refusal,
};

/// Everything that isn't finished is written down after this pause at the latest.
const WRITE_MS: u64 = 500;
pub(crate) const SLOT: &str = "drive/waiting";
/// Whoever isn't in the workspace any more sees none of it.
const WORKSPACE: &str = "workspace";

const LEFT: &str = "You aren’t in this workspace any more.";
const NOT_KNOWN: &str = "This file isn’t here yet. Try again in a moment.";
const GONE: &str = "This file is gone, or you can’t use it any more.";

/// So many bytes of steps a decision can have, see [`Drive::decide`]. A record on the disk has a bit
/// more than that.
pub const MOST_DECIDED: usize = MAX_DRAFT - 16 * 1024;
/// The same for all of what is sent. The record has a few numbers besides.
const MOST_WORK: usize = MAX_DRAFT - 4 * 1024;
const TOO_LARGE: &str =
    "This is too large to be saved this way. Keep one version as a whole, or both as two files.";
const DAMAGED: &str = "Something that was on its way before can’t be read on this device any more. Look whether \
                       everything has arrived.";

/// The record of one operation. Each has everything that a restart needs to go on with it.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Record<'a> {
    Up {
        upload: &'a uploads::Kept,
        /// What makes a file of it. The two are never apart, or a restart would make it twice.
        save: Option<&'a Save>,
    },
    Down(&'a loads::Kept),
    Save(&'a Save),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Found {
    Up {
        upload: Box<uploads::Kept>,
        save: Option<Box<Save>>,
    },
    Down(Box<loads::Kept>),
    Save(Box<Save>),
}

impl Found {
    fn numbers(&mut self) -> Vec<&mut u64> {
        match self {
            Self::Up { upload, save } => {
                let mut all = vec![&mut upload.number, &mut upload.batch];
                if let Some(save) = save {
                    all.push(&mut save.number);
                    all.extend(save.upload.as_mut());
                }
                all
            }
            Self::Down(load) => vec![&mut load.number, &mut load.batch],
            Self::Save(save) => vec![&mut save.number],
        }
    }
}

/// What this device has of files, and which of them have something that isn't saved. Everything
/// that is on its way has a [`Record`] of its own.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Waiting {
    kept: Vec<keeps::Entry>,
    /// Files and Google documents with something that isn't saved.
    pub edited: Vec<Id>,
    pub docs: Vec<Id>,
    /// Channels whose lists this device has.
    channels: BTreeSet<Id>,
}

/// One for each account. See the README.
pub struct Drive {
    pub(crate) hub: Hub,
    lists: Lists,
    pub(crate) sheets: Sheets,
    pub(crate) docs: Docs,
    searches: Searches,
    changes: Changes,
    /// Changes that wait for a look at the picture, or for an answer.
    passings: Passings,
    refers: Refers,
    pub(crate) saves: Saves,
    pub(crate) uploads: Uploads,
    loads: Loads,
    google: Google,
    keeps: Keeps,
    /// Channels whose lists this device has.
    channels: BTreeSet<Id>,
    /// So many answers of the store are missing until what was unfinished before a restart is
    /// here.
    missing: u8,
    /// When [`Waiting`] has to be written down.
    write_at: Option<u64>,
    /// The files and Google documents in it with something that isn't saved.
    edited: (Vec<Id>, Vec<Id>),
    /// Files that are gone, and why, before the device has said what is kept of them.
    late: BTreeMap<Id, String>,
    /// What is gone and still on screen, and when to ask for it again.
    backs: Backs,
    /// The channels that this person sees, as the app said last. Nothing before it has.
    there: Option<BTreeSet<Id>>,
    /// The account isn't in the workspace any more, and the device hasn't said yet what it has.
    leaves: bool,
}

impl Drive {
    /// For the account of `me`. `can` says what this app can show and change.
    pub fn new(me: Id, can: Can, chance: Chance) -> (Self, Out) {
        let mut hub = Hub::new(me, chance);
        let own = format!("user:{}", hub.me);
        hub.load(Slot::new(own.clone(), SLOT));
        hub.want(Want::Store(Job(Stored::Scan)));
        hub.want(Want::Follow(own));
        let out = std::mem::take(&mut hub.out);
        let this = Self {
            hub,
            lists: Lists::default(),
            sheets: Sheets::new(can),
            docs: Docs::default(),
            searches: Searches::default(),
            changes: Changes::default(),
            passings: Passings::default(),
            refers: Refers::default(),
            saves: Saves::default(),
            uploads: Uploads::default(),
            loads: Loads::default(),
            google: Google::default(),
            keeps: Keeps::default(),
            channels: BTreeSet::new(),
            missing: 2,
            write_at: None,
            edited: (vec![], vec![]),
            late: BTreeMap::new(),
            backs: Backs::default(),
            there: None,
            leaves: false,
        };
        (this, out)
    }

    // What the views read.

    pub fn me(&self) -> &Id {
        &self.hub.me
    }

    /// Without a connection, nothing but uploads, downloads and typing is taken.
    pub fn is_online(&self) -> bool {
        self.hub.is_online()
    }

    /// The lists that there are, in the order of the sidebar.
    pub fn entries(&self, channels: &[Channel]) -> Vec<Entry> {
        entries(channels, self.google.is_connected())
    }

    pub fn list(&self, shelf: &Shelf) -> Option<&List> {
        self.lists.get(shelf)
    }

    pub fn file(&self, file: &Id) -> Option<&Sheet> {
        self.sheets.get(file)
    }

    pub fn doc(&self, google: &Id) -> Option<&Doc> {
        self.docs.get(google)
    }

    pub fn found(&self, view: u64) -> Option<&Search> {
        self.searches.get(view)
    }

    pub fn google(&self) -> &Google {
        &self.google
    }

    /// What is on its way for a file, such as another name. Say so beside it.
    pub fn changing<'a>(&'a self, file: &'a Id) -> impl Iterator<Item = &'a Change> + 'a {
        self.changes.of(file).chain(self.passings.of(file))
    }

    /// Whether something is lost if the app ends, even if it writes down everything before that: a
    /// new name, place or the like that is on its way, and [`rescued`](Self::rescued) words. What
    /// somebody typed isn't among them, see [`rest`](Self::rest).
    pub fn has_changes(&self) -> bool {
        !(self.changes.is_empty() && self.passings.is_empty()) || !self.hub.rescued.is_empty()
    }

    /// The disk hasn't got everything yet that somebody typed or began. That would be lost if the
    /// app ended this moment.
    pub fn is_writing(&self) -> bool {
        self.hub.is_behind()
    }

    /// The app is about to end. What waited for an earlier write goes to the store at once.
    /// **Then wait until the store has done all of its [jobs](crate::Job):** the newest words are
    /// in the last of them. If the app goes on after all, so does this.
    pub fn rest(&mut self, now: Now) -> Out {
        self.hub.rest();
        self.finish(now)
    }

    /// The device can't write something down, for example because its disk is full. **Say so:**
    /// until it can, that isn't sent to the server either. It is tried again by itself.
    pub fn is_unkept(&self) -> bool {
        self.hub.is_failing()
    }

    /// Words that somebody typed and that can't be saved any more, because access has ended. They
    /// are nowhere else, also if the file wasn't open. Offer them until somebody has
    /// [taken](Self::take_rescued) them.
    pub fn rescued(&self) -> &[Rescued] {
        &self.hub.rescued
    }

    /// Nobody needs the words from this file any more.
    pub fn take_rescued(&mut self, file: &Id, now: Now) -> Out {
        self.hub.rescued.retain(|own| own.file != *file);
        self.hub.say(Say::Moving);
        self.finish(now)
    }

    /// New content for this file is on its way.
    pub fn is_saving(&self, file: &Id) -> bool {
        self.saves.is_busy(file)
    }

    pub fn uploads(&self) -> Vec<Going> {
        self.uploads.going(self.is_online())
    }

    pub fn batches(&self) -> Vec<Batch> {
        self.uploads.batches()
    }

    /// Copies of chosen files that are still needed, once [`Drive::is_ready`]. Every other one
    /// can be deleted.
    pub fn sources(&self) -> impl Iterator<Item = &str> {
        self.uploads.sources()
    }

    pub fn loads(&self) -> Vec<Leaving> {
        self.loads.going()
    }

    /// A list is being read, to save everything that is in it.
    pub fn is_listing(&self) -> bool {
        self.loads.is_listing()
    }

    /// What wasn't finished before a restart is here again.
    pub fn is_ready(&self) -> bool {
        self.missing == 0
    }

    /// Whether a file can be read here without a connection, and whether somebody chose that.
    pub fn kept(&self, file: &Id) -> Option<bool> {
        let entry = self.keeps.get(file).filter(|entry| entry.revision > 0)?;
        Some(entry.chosen)
    }

    /// Whatever this device knows of a file.
    fn known(&self, file: &Id) -> Option<&File> {
        let open = self.sheets.get(file).and_then(Sheet::file);
        open.or_else(|| self.lists.file(file))
    }

    // What someone does with lists.

    /// Opens a list for a view. Several share it, and each closes it again.
    pub fn open_list(&mut self, shelf: &Shelf, now: Now) -> Out {
        if let Shelf::Channel(channel) = shelf
            && self.channels.insert(channel.clone())
        {
            self.soon(now);
        }
        self.lists.open(&mut self.hub, shelf, now);
        self.finish(now)
    }

    pub fn close_list(&mut self, shelf: &Shelf, now: Now) -> Out {
        self.lists.close(&mut self.hub, shelf, now);
        self.finish(now)
    }

    /// Someone comes near the end of a list.
    pub fn more(&mut self, shelf: &Shelf, now: Now) -> Out {
        self.lists.more(&mut self.hub, shelf);
        self.finish(now)
    }

    /// All channels that this person sees now, or none if the last one is gone. What this device
    /// keeps of others is erased, also what it only finds later. So call it only once
    /// `Lists::has_all_channels` says yes: one that is still on its way would count as gone.
    pub fn channels(&mut self, channels: &[Channel], now: Now) -> Out {
        let there: BTreeSet<Id> = channels.iter().map(|channel| channel.id.clone()).collect();
        let had = std::mem::take(&mut self.channels);
        let (still, gone) = had.into_iter().partition(|id| there.contains(id));
        self.channels = still;
        self.there = Some(there);
        self.lose_channels(gone, now);
        // A channel can be back, with its list and the files in it.
        self.backs.all_soon();
        self.finish(now)
    }

    fn lose_channels(&mut self, gone: BTreeSet<Id>, now: Now) {
        for id in &gone {
            let stream = format!("files:channel:{id}");
            self.lists.closed(&mut self.hub, &stream);
        }
        if !gone.is_empty() {
            self.soon(now);
        }
    }

    /// Looks for files with all of these words in their name. Without any the search is over.
    pub fn search(&mut self, view: u64, text: &str, now: Now) -> Out {
        let here = self.lists.files();
        self.searches.start(&mut self.hub, view, text, here);
        self.finish(now)
    }

    pub fn find_more(&mut self, view: u64, now: Now) -> Out {
        self.searches.more(&mut self.hub, view);
        self.finish(now)
    }

    pub fn end_search(&mut self, view: u64) {
        self.searches.end(view);
    }

    /// Changes what a file is called, where it is, or who may use it. [`Say::Acted`] says what
    /// came of it, under this number.
    ///
    /// Before anybody new can read a picture, the server looks at it. If it says something,
    /// there is [`Say::Asks`] with the same number, and nothing changes before
    /// [`answer`](Self::answer).
    pub fn change(&mut self, file: &Id, change: Change, now: Now) -> (u64, Out) {
        let known = self.known(file).cloned();
        let (act, known) = (self.hub.number(), known.as_ref());
        let refused = Changes::refusal(&self.hub, known, &change).is_some();
        if change.opens(known) && !refused {
            self.passings.look(&mut self.hub, act, file, known, change);
        } else {
            let change = (change, None);
            self.changes.start(&mut self.hub, act, file, known, change);
        }
        (act, self.finish(now))
    }

    /// The question after [`Say::Asks`], for as long as it waits.
    pub fn asks(&self, act: u64) -> Option<Ask> {
        self.passings.asks(act)
    }

    /// The file whose change waits under this number.
    pub fn changed_file(&self, act: u64) -> Option<&Id> {
        self.passings.file(act)
    }

    /// Whether the server still looks at the picture of this change.
    pub fn is_looking(&self, act: u64) -> bool {
        self.passings.is_looking(act)
    }

    /// The answer to [`asks`](Self::asks). [`Take::Leave`] gives the change up, also while it is
    /// still looked at, and then nothing more is said about it. With [`Take::Clean`] the file
    /// stays where it is, and [`Say::Saved`] names the copy that others can read.
    pub fn answer(&mut self, act: u64, take: Take, now: Now) -> Out {
        let file = self.passings.file(act).cloned();
        let newest = file.and_then(|file| self.known(&file).map(|file| file.revision));
        if let Some(passing) = self.passings.answer(&mut self.hub, act, take, newest) {
            self.pass(act, passing, take);
        }
        self.finish(now)
    }

    /// Nothing is left to ask.
    fn pass(&mut self, act: u64, passing: Passing, take: Take) {
        let known = self.known(&passing.file).cloned();
        if take != Take::Clean {
            let change = (passing.change.clone(), passing.looked());
            let file = &passing.file;
            return self
                .changes
                .start(&mut self.hub, act, file, known.as_ref(), change);
        }
        let work = known.as_ref().ok_or(NOT_KNOWN.to_owned());
        match work.and_then(|file| passing.copy(&self.hub, file)) {
            Ok(work) => {
                self.saves.start_as(act, None, work);
            }
            Err(why) => Saves::refused(&mut self.hub, act, why),
        }
    }

    /// Something shows a link to these files, such as a card, and says what they are called.
    /// Call it again after [`Say::Referred`], as long as they are shown.
    pub fn need(&mut self, files: &[Id], now: Now) -> Out {
        for file in files {
            self.refers.need(&mut self.hub, file);
            if let Some(known) = self.known(file).cloned() {
                self.refers.learn(&mut self.hub, &known);
            }
        }
        self.finish(now)
    }

    /// What there is to say about a file of [`need`](Self::need).
    pub fn referred(&self, file: &Id) -> Option<&Referred> {
        self.refers.get(file)
    }

    // What someone does with an open file.

    /// Opens a file for a view. Several share it, and each closes it again.
    pub fn open_file(&mut self, file: &Id, now: Now) -> Out {
        let known = self.lists.file(file).cloned();
        self.sheets.open(&mut self.hub, file, known.as_ref(), now);
        self.finish(now)
    }

    pub fn close_file(&mut self, file: &Id, now: Now) -> Out {
        let newer = self.sheets.is_newer(file);
        self.sheets.close(&mut self.hub, file);
        self.sheets.pump(&mut self.hub, now);
        if newer && self.sheets.get(file).is_none() {
            self.keeps.refresh(&mut self.hub, file);
        }
        self.finish(now)
    }

    /// Reads the version that [`Sheet::content`] is of, for a view that has nothing of it. Asking
    /// again while it is on its way, or after it couldn't be read, changes nothing.
    pub fn read_current(&mut self, file: &Id, now: Now) -> Out {
        self.sheets.read_current(&mut self.hub, file);
        self.finish(now)
    }

    /// Reads a version, such as one of the history. [`Sheet::content_of`] has what is there.
    pub fn read_version(&mut self, file: &Id, revision: i64, now: Now) -> Out {
        self.sheets.read_version(&mut self.hub, file, revision);
        self.finish(now)
    }

    pub fn history(&mut self, file: &Id, now: Now) -> Out {
        self.sheets.history(&mut self.hub, file);
        self.finish(now)
    }

    /// Reads both versions of a conflict.
    pub fn read_both(&mut self, file: &Id, compared: &Compared, now: Now) -> Out {
        for side in [Side::Current, Side::Other] {
            self.sheets.read_side(&mut self.hub, file, compared, side);
        }
        self.finish(now)
    }

    /// Someone typed. It is written down at once, and saved after a short pause. If it can't be
    /// changed, this says why, and the view has to take it back.
    pub fn edit(&mut self, file: &Id, edits: Edits, now: Now) -> (Result<(), String>, Out) {
        let result = self.sheets.edit(&mut self.hub, file, None, edits, now);
        self.soon(now);
        (result, self.finish(now))
    }

    /// The same for a screen that shows the version `seen`, which others can have replaced by
    /// now. The places in `edits` are those of that version, and the server finds them in the
    /// newer one or says that they don't fit any more.
    pub fn edit_seen(
        &mut self,
        file: &Id,
        seen: i64,
        edits: Edits,
        now: Now,
    ) -> (Result<(), String>, Out) {
        let result = self
            .sheets
            .edit(&mut self.hub, file, Some(seen), edits, now);
        self.soon(now);
        (result, self.finish(now))
    }

    /// The same for whoever still has their [own text](Sheet::own_text) on screen, although the
    /// file [stands apart](Sheet::is_apart) from it by now: an input method was at work, and took no
    /// other text.
    pub fn edit_own(&mut self, file: &Id, edits: Edits, now: Now) -> (Result<(), String>, Out) {
        let result = self.sheets.edit_own(&mut self.hub, file, None, edits, now);
        self.soon(now);
        (result, self.finish(now))
    }

    /// After [`Sheet::stop`]: does what [`Sheet::put_over`] has `offered` with this person's text. If
    /// there is another version by now, or something else would come of it, this is false and nothing
    /// has changed: nobody has seen that yet.
    pub fn put_over(&mut self, file: &Id, offered: PutOver, now: Now) -> (bool, Out) {
        let done = self.sheets.put_over(&mut self.hub, file, offered, now);
        (done, self.finish(now))
    }

    /// After [`Sheet::stop`]: these steps are still wanted, with the places that they have in
    /// the version that is shown now. `None` gives them up, which only the person may say.
    pub fn go_on(&mut self, file: &Id, unsaved: Option<Edits>, now: Now) -> Out {
        self.sheets.go_on(&mut self.hub, file, unsaved, now);
        self.finish(now)
    }

    /// Saves what doesn't fit any more beside the current version. Then somebody has to decide.
    pub fn save_beside(&mut self, file: &Id, now: Now) -> (bool, Out) {
        let done = self.sheets.save_beside(&mut self.hub, file, now);
        (done, self.finish(now))
    }

    /// Makes an old version the current one again.
    pub fn restore(&mut self, file: &Id, revision: i64, now: Now) -> (u64, Out) {
        let base = self.known(file).map(|file| file.revision);
        let once = google::once(&self.hub);
        let work = match (base, once) {
            (Some(base), Ok(once)) => Ok(Work::Restore(Restore {
                file: file.clone(),
                once,
                base,
                revision,
            })),
            (None, _) => Err(NOT_KNOWN.to_owned()),
            (_, Err(why)) => Err(why),
        };
        self.save(work, now)
    }

    /// Goes one of one's own changes back, or forth again: [`Sheet::way`] says whether that is
    /// possible, and whether somebody has to be asked first. Without `beside` nothing is done if
    /// others have changed the file meanwhile.
    pub fn step(&mut self, file: &Id, go: Go, beside: bool, now: Now) -> Option<(u64, Out)> {
        let way = self.sheets.get(file)?.way(go)?;
        if way.beside && !beside {
            return None;
        }
        let work = google::once(&self.hub).map(|once| {
            Work::Restore(Restore {
                file: file.clone(),
                once,
                base: way.base,
                revision: way.revision,
            })
        });
        let begun = work.is_ok();
        let (act, out) = self.save(work, now);
        if let Some(sheet) = self.sheets.get_mut(file).filter(|_| begun) {
            sheet.goes(act, go, way.beside);
        }
        Some((act, out))
    }

    /// Ends a conflict. `compared` is what the person has seen, from [`Sheet::compare`]. One with more
    /// than [`MOST_DECIDED`] is refused.
    pub fn decide(&mut self, compared: &Compared, decision: Decision, now: Now) -> (u64, Out) {
        let once = google::once(&self.hub);
        let work = once.map(|once| {
            let resolve: Resolve = compared.decide(once, decision);
            Work::Resolve(resolve)
        });
        self.save(work, now)
    }

    /// An ID for a file that somebody makes, such as the second one of "keep both".
    pub fn new_id(&self) -> Option<Id> {
        self.hub.new_id()
    }

    /// Makes an empty file. [`Say::Saved`] names it, to open it.
    pub fn new_file(
        &mut self,
        name: &str,
        format: Format,
        place: &FilePlace,
        people: &[Person],
        now: Now,
    ) -> (u64, Out) {
        let name = name.trim().to_owned();
        let work = match (self.hub.new_id(), google::once(&self.hub)) {
            _ if name.is_empty() => Err("Enter a name.".to_owned()),
            (Some(file), Ok(once)) => Ok(Work::New(New {
                file,
                once,
                name,
                format,
                place: place.clone(),
                people: people.to_vec(),
            })),
            _ => Err(NO_CHANCE.to_owned()),
        };
        self.save(work, now)
    }

    /// Decides something about a link to Google Drive, from `aulora_client_files::link`.
    pub fn decide_link(&mut self, file: &Id, link: &Id, step: LinkStep, now: Now) -> (u64, Out) {
        let act = self.hub.number();
        if self.is_online() {
            let order = aulora_api::files::Decide {
                link: link.clone(),
                step,
            };
            let asked = Asked::Decide {
                act,
                file: file.clone(),
                link: link.clone(),
            };
            self.hub.send(order, asked);
        } else {
            Saves::refused(&mut self.hub, act, OFFLINE.into());
        }
        (act, self.finish(now))
    }

    /// Asks how a link stands now, before somebody ends it.
    pub fn look_at_link(&mut self, file: &Id, link: &Id, now: Now) -> Out {
        if self.is_online() {
            let order = aulora_api::files::GetLink { link: link.clone() };
            let (file, link) = (file.clone(), link.clone());
            self.hub.send(order, Asked::Link { file, link });
        }
        self.finish(now)
    }

    /// Keeps a file on this device for reading without a connection, or no longer.
    pub fn keep(&mut self, file: &Id, keep: bool, now: Now) -> (Result<(), String>, Out) {
        let known = self.known(file).cloned();
        let result = match known {
            Some(file) => self.keeps.choose(&mut self.hub, &file, keep),
            None => Err(NOT_KNOWN.into()),
        };
        self.hub.say(Say::Kept);
        if self.is_ready() {
            // The app can end at any moment, and nobody makes this choice twice.
            self.write_down();
        } else {
            self.soon(now);
        }
        (result, self.finish(now))
    }

    // What someone sends and gets.

    /// Adds files that someone chose. `folder` is the name of a whole folder, and each file then
    /// comes with the name of the folder that it lies in: the server has no folders, so files of
    /// the same name are told apart by it. Gives the number of the batch.
    pub fn upload(
        &mut self,
        folder: Option<String>,
        files: Vec<(Source, String)>,
        place: &FilePlace,
        people: &[Person],
        now: Now,
    ) -> (u64, Out) {
        let batch = self
            .uploads
            .add(&mut self.hub, folder, files, place, people);
        (batch, self.finish(now))
    }

    /// Whether anybody else can read a file, so that a [`Telling`](crate::Telling) is needed
    /// before anything new gets into it. Also if nobody knows.
    pub fn others_read(&self, file: &Id) -> bool {
        let file = self.known(file);
        file.is_none_or(|file| others_read_file(file, &self.hub.me))
    }

    /// Uploads a new version of a file. `seen` is the version that somebody had before them when
    /// they wanted that, and not the one that is there once they have chosen: if others were
    /// faster, both wait for a decision.
    pub fn replace(
        &mut self,
        file: &Id,
        seen: i64,
        source: Source,
        now: Now,
    ) -> (Result<u64, String>, Out) {
        let known = self.known(file).cloned();
        let result = match known {
            Some(file) => {
                // Their own changes since then are in what they saw.
                let sheet = self.sheets.get(&file.id);
                let seen = sheet.map_or(seen, |sheet| sheet.became(seen));
                self.uploads.replace(&mut self.hub, &file, seen, source)
            }
            None => Err(NOT_KNOWN.into()),
        };
        (result, self.finish(now))
    }

    /// An upload or a download by its number, or all of a batch.
    pub fn pause(&mut self, number: u64, paused: bool, now: Now) -> Out {
        self.uploads.pause(&mut self.hub, number, paused);
        self.loads.pause(&mut self.hub, number, paused);
        self.finish(now)
    }

    pub fn cancel(&mut self, number: u64, now: Now) -> Out {
        self.uploads.cancel(&mut self.hub, number);
        self.loads.cancel(&mut self.hub, number);
        self.finish(now)
    }

    /// Tries what went wrong once more. `source` is where the file is now, if it had to be
    /// chosen again.
    pub fn upload_again(&mut self, number: u64, source: Option<Source>, now: Now) -> Out {
        self.uploads.again(&mut self.hub, number, source);
        self.finish(now)
    }

    pub fn load_again(&mut self, number: u64, now: Now) -> Out {
        self.loads.again(&mut self.hub, number);
        self.finish(now)
    }

    /// Forgets everything that is over, in both directions.
    pub fn clear(&mut self, now: Now) -> Out {
        self.uploads.clear(&mut self.hub);
        self.loads.clear(&mut self.hub);
        self.finish(now)
    }

    /// Saves files to this device, or gets their bytes for a view. `revision` is for an old
    /// version of a single one. Gives the number of the batch.
    pub fn load(
        &mut self,
        files: &[Id],
        revision: Option<i64>,
        to: &To,
        now: Now,
    ) -> (Result<u64, String>, Out) {
        let of = |id: &Id| {
            let file = self.known(id)?;
            let sheet = self.sheets.get(id);
            let versions = sheet.and_then(Sheet::versions);
            let revision = revision.unwrap_or(file.revision);
            // The size of the current version says nothing about that of another one.
            let size = match versions.and_then(|versions| versions.get(revision)) {
                Some(version) => Some(version.size),
                None => (revision == file.revision).then_some(file.size),
            };
            let size = size.map(u64::try_from).transpose().ok()?;
            Some((id.clone(), revision, file.name.clone()?, size))
        };
        let all: Option<Vec<_>> = files.iter().map(of).collect();
        let result = match all {
            Some(all) => Ok(self.loads.add(&mut self.hub, &all, to, None)),
            None => Err(NOT_KNOWN.to_owned()),
        };
        (result, self.finish(now))
    }

    /// Saves everything that is in a list to a folder of this device.
    pub fn load_list(&mut self, shelf: &Shelf, folder: String, now: Now) -> (u64, Out) {
        if !self.is_online() {
            self.hub.tell(OFFLINE);
            return (0, self.finish(now));
        }
        let batch = self.loads.sweep(&mut self.hub, shelf, folder);
        (batch, self.finish(now))
    }

    // Google Drive.

    pub fn open_google(&mut self, now: Now) -> Out {
        self.google.open(&mut self.hub);
        self.finish(now)
    }

    pub fn close_google(&mut self, now: Now) -> Out {
        self.google.close();
        self.finish(now)
    }

    /// Somebody comes back from Google's picker, or wants to see what they picked.
    pub fn ask_picks(&mut self, now: Now) -> Out {
        self.google.pick(&mut self.hub);
        self.finish(now)
    }

    /// Asks for what has to be shown before a file is linked.
    /// [`Google::terms`] and [`Google::history`] have it then.
    pub fn ask_terms(&mut self, pick: &aulora_api::files::Picked, now: Now) -> Out {
        self.google.ask_terms(&mut self.hub);
        self.google.ask_history(&mut self.hub, pick);
        self.finish(now)
    }

    /// Keeps a picked file the same here and there. [`Google::terms`] and [`Google::history`] were
    /// shown in full, and the person has agreed.
    pub fn link_pick(
        &mut self,
        pick: &Picked,
        place: &FilePlace,
        people: &[Person],
        now: Now,
    ) -> (u64, Out) {
        let (place, people) = (place.clone(), people.to_vec());
        let result = self.google.link(&mut self.hub, pick, place, people);
        let act = self.act(result);
        (act, self.finish(now))
    }

    /// Copies a picked file into a new one here.
    pub fn import_pick(
        &mut self,
        pick: &Picked,
        place: &FilePlace,
        people: &[Person],
        now: Now,
    ) -> (u64, Out) {
        let work = google::import(&self.hub, pick, place.clone(), people.to_vec());
        self.save(work, now)
    }

    /// Puts a picked Google document into this person's own list.
    pub fn add_pick(&mut self, pick: &Picked, now: Now) -> (u64, Out) {
        let act = self.google.add(&mut self.hub, pick);
        (act, self.finish(now))
    }

    pub fn remove_doc(&mut self, google: &Id, now: Now) -> (u64, Out) {
        let act = self.google.remove(&mut self.hub, google);
        (act, self.finish(now))
    }

    /// Has Google write a document into a new file here, which others can read.
    pub fn copy_doc(
        &mut self,
        google: &Id,
        format: Format,
        place: &FilePlace,
        people: &[Person],
        now: Now,
    ) -> (u64, Out) {
        let work = google::copy(&self.hub, google, format, place.clone(), people.to_vec());
        self.save(work, now)
    }

    /// Makes a file of one's own out of a version of a PDF, with its marks drawn into the pages.
    /// `mark` is what its name says of that.
    pub fn draw_copy(&mut self, file: &Id, revision: i64, mark: &str, now: Now) -> (u64, Out) {
        let known = self.known(file).and_then(|file| file.name.clone());
        let work = known.ok_or(NOT_KNOWN.to_owned()).and_then(|name| {
            Ok(Work::CopyDrawn(CopyDrawn {
                file: file.clone(),
                revision,
                copy: self.hub.new_id().ok_or(NO_CHANCE)?,
                once: google::once(&self.hub)?,
                name: name_beside(&name, mark),
            }))
        });
        self.save(work, now)
    }

    /// Fetches such a copy again, as a new version.
    pub fn refresh_copy(&mut self, file: &Id, now: Now) -> (u64, Out) {
        let work = google::refresh(&self.hub, file);
        self.save(work, now)
    }

    /// Asks which links stop with the connection. Show [`Google::affected`] first.
    pub fn preview_disconnect(&mut self, now: Now) -> Out {
        self.google.preview(&mut self.hub);
        self.finish(now)
    }

    pub fn disconnect(&mut self, now: Now) -> (u64, Out) {
        let result = self.google.disconnect(&mut self.hub);
        let act = self.act(result);
        (act, self.finish(now))
    }

    pub fn open_doc(&mut self, google: &Id, now: Now) -> Out {
        self.docs.open(&mut self.hub, google);
        self.finish(now)
    }

    pub fn close_doc(&mut self, google: &Id, now: Now) -> Out {
        self.docs.close(google);
        self.docs.pump(&mut self.hub, now);
        self.finish(now)
    }

    pub fn show_tab(&mut self, google: &Id, tab: String, now: Now) -> Out {
        self.docs.show_tab(&mut self.hub, google, tab);
        self.finish(now)
    }

    /// Somebody scrolls to these cells of a sheet: the row and column of the first, from zero,
    /// and how many of both.
    pub fn show_cells(&mut self, google: &Id, at: (u32, u32), count: (u32, u32), now: Now) -> Out {
        self.docs.show_cells(&mut self.hub, google, at, count);
        self.finish(now)
    }

    /// Reads the document as a whole, to look at. What came is in [`Doc::overview`], and stays there
    /// until a newer one is here.
    pub fn show_all(&mut self, google: &Id, now: Now) -> Out {
        self.docs.show_all(&mut self.hub, google);
        self.finish(now)
    }

    /// As [`Drive::edit_seen`]. `seen` is [`Doc::revision`] of what is on screen, and `tab` its
    /// [`Doc::tab`].
    pub fn edit_doc(
        &mut self,
        google: &Id,
        seen: &str,
        tab: Option<&str>,
        edits: Edits,
        now: Now,
    ) -> (Result<(), String>, Out) {
        let docs = &mut self.docs;
        let result = docs.edit(&mut self.hub, google, seen, tab, edits, now);
        self.soon(now);
        (result, self.finish(now))
    }

    /// As [`Drive::go_on`].
    pub fn go_on_doc(&mut self, google: &Id, unsaved: Option<Edits>, now: Now) -> Out {
        self.docs.go_on(&mut self.hub, google, unsaved, now);
        self.finish(now)
    }

    // What happened.

    /// Everything that the connection says.
    pub fn hear(&mut self, news: &News, now: Now) -> Out {
        match news {
            News::Welcome { epoch, .. } => self.online(*epoch, now),
            News::Link(link) if *link != Connected::Online => self.offline(now),
            News::Snapshot { stream, data, .. } => {
                if stream.starts_with("files:") {
                    self.lists.snapshot(&mut self.hub, stream, data, now);
                } else if let Some(file) = file_of(stream) {
                    let news = self.sheets.snapshot(&mut self.hub, &file, data, now);
                    self.learn(&file, news, now);
                }
            }
            News::Event {
                stream, kind, data, ..
            } => {
                if stream.starts_with("files:") {
                    let file = data.as_ref().and_then(|data| data["file"].as_str());
                    if let Some(file) = file.and_then(Id::new) {
                        self.lists.event(&mut self.hub, stream, &file, now);
                    }
                } else if let Some(file) = file_of(stream) {
                    self.sheets.event(&mut self.hub, &file, now);
                } else if *stream == self.own() {
                    self.google.event(&mut self.hub, kind);
                    // A link can stand differently now, and the file itself has no event for it.
                    let file = data.as_ref().and_then(|data| data["file"].as_str());
                    if let Some(file) = file.and_then(Id::new).filter(|_| kind == "file_notice") {
                        self.sheets.event(&mut self.hub, &file, now);
                    }
                }
            }
            News::Ready { stream } => self.lists.ready(&mut self.hub, stream),
            News::Closed { stream, error } => self.closed(stream, &refusal(error), now),
            _ => {}
        }
        self.finish(now)
    }

    /// The answer to [`Want::Ask`], [`Want::Send`] or [`Want::Put`].
    pub fn answered(&mut self, ask: u64, answer: Result<String, Failure>, now: Now) -> Out {
        if let Some(asked) = self.hub.answered(ask) {
            self.route(asked, answer, now);
        }
        self.finish(now)
    }

    /// The bytes of [`Want::Fetch`].
    pub fn fetched(&mut self, ask: u64, answer: Result<Bytes, Failure>, now: Now) -> Out {
        if let Some(Asked::Bytes { load, length }) = self.hub.answered(ask) {
            self.loads
                .fetched(&mut self.hub, (load, length), answer, now);
        }
        self.finish(now)
    }

    /// What came of [`Want::Change`].
    pub fn done(&mut self, act: u64, result: Result<Value, Failure>, now: Now) -> Out {
        let Some(acted) = self.hub.done(act) else {
            return self.finish(now);
        };
        match acted {
            Acted::Change { own, file, change } => {
                let failed = result.as_ref().err();
                self.changes
                    .done(&mut self.hub, own, failed.map_or(Ok(()), Err));
                if result.is_ok() {
                    if change == Change::Undelete {
                        self.late.remove(&file);
                        self.sheets.back(&mut self.hub, &file, now);
                    }
                    self.look(&file);
                }
            }
            Acted::Start { upload, round } => {
                let answer = result.and_then(|value| parsed(Ok(value.to_string())));
                self.uploads
                    .started(&mut self.hub, (upload, round), answer, now);
            }
            Acted::Finish { upload, round } => {
                let answer = result.map(drop);
                self.uploads
                    .finished(&mut self.hub, (upload, round), answer, now);
            }
            Acted::RemoveGoogle | Acted::Disconnect => {
                let result = result.map(drop);
                self.google.came(&mut self.hub, act, result);
            }
            Acted::Nothing => {}
        }
        self.finish(now)
    }

    /// What came of a [`Job`](crate::Job).
    pub fn back(&mut self, back: Back, now: Now) -> Out {
        match back.0 {
            Kept::Wrote { write, done } => self.hub.wrote(write, done, now),
            Kept::Scanned { texts, damaged } => {
                self.hub.was_read(&None);
                self.scanned(&texts, damaged, now);
            }
            // What was on its way isn't known yet, so nothing may take its place.
            Kept::Unscanned => self.hub.unread(None, now),
            Kept::Loaded { slot, text } if slot.name == SLOT => {
                self.hub.was_read(&Some(slot));
                self.resume(&text, now);
            }
            Kept::Unread {
                slot,
                damaged: false,
            } if slot.name == SLOT => self.hub.unread(Some(slot), now),
            Kept::Unread { slot, .. } if slot.name == SLOT => {
                // It only names files, and has no words of anybody. Each file still has its own.
                self.hub.give_up(slot);
                self.hub.tell(DAMAGED);
                self.resume("", now);
            }
            Kept::Loaded { slot, text } => self.loaded(&slot, Some(&text), now),
            Kept::Unread { slot, damaged } => {
                // The server has everything else, so a new one can take its place.
                if damaged && slot.name != EDITS_SLOT {
                    self.hub.give_up(slot.clone());
                }
                self.loaded(&slot, None, now);
            }
        }
        if self.leaves {
            self.all_gone();
        }
        self.finish(now)
    }

    /// Without a `text`, nobody can say what is there.
    fn loaded(&mut self, slot: &Slot, text: Option<&str>, now: Now) {
        if self
            .lists
            .loaded(&mut self.hub, slot, text.unwrap_or_default())
        {
            return;
        }
        self.sheets.loaded(&mut self.hub, slot, text, now);
        self.docs.loaded(&mut self.hub, slot, text, now);
        if let Some(file) = file_of(&slot.stream) {
            self.end_late(&file, now);
        }
    }

    /// Access has ended before, and what was typed there is known now, or can't be read at all.
    fn end_late(&mut self, file: &Id, now: Now) {
        if !self.sheets.is_waiting(file)
            && let Some(why) = self.late.remove(file)
        {
            self.ended(file, &why, now);
        }
    }

    /// Goes on with a file although this device [can't say](Sheet::is_unknown) what was typed there
    /// before. If there was something, it is gone after this, so **somebody has to choose it.**
    pub fn start_without_draft(&mut self, file: &Id, now: Now) -> Out {
        self.sheets.start_without(&mut self.hub, file);
        self.end_late(file, now);
        self.finish(now)
    }

    /// The same for a Google document, see [`Doc::is_unknown`].
    pub fn start_doc_without_draft(&mut self, google: &Id, now: Now) -> Out {
        self.docs.start_without(&mut self.hub, google);
        self.finish(now)
    }

    /// The bytes of [`Want::Read`], or nothing if the file isn't there any more, or is another.
    pub fn read(&mut self, read: &Read, bytes: Option<Bytes>, now: Now) -> Out {
        self.uploads.read(&mut self.hub, read, bytes);
        self.finish(now)
    }

    /// What came of [`Want::Write`] for a view.
    pub fn wrote(&mut self, load: u64, result: Result<(), String>, now: Now) -> Out {
        self.wrote_part(load, result.map(|()| String::new()), now)
    }

    /// The same for a file. It says the sum of all that is written until there, by which the app
    /// knows the bytes again after a restart: the disk can have others in their place, or another
    /// file.
    pub fn wrote_part(&mut self, load: u64, result: Result<String, String>, now: Now) -> Out {
        self.loads.wrote(&mut self.hub, load, result);
        self.finish(now)
    }

    /// The same if the last part is written too, and the disk can't give the file its name. `why` tells
    /// somebody where it is and what they can do. It stays there until they [`cancel`](Self::cancel) the
    /// download, and trying again writes the last part once more.
    pub fn not_named(&mut self, load: u64, why: String, now: Now) -> Out {
        self.loads.not_named(&mut self.hub, load, why);
        self.finish(now)
    }

    /// The same for a view, but the next part is the one that begins at `from`, a multiple of
    /// [`PART`](aulora_api::attachments::PART). It is for a player, which needs the end of a file
    /// first or goes on somewhere else. From then on only the app knows which parts it has, so no
    /// part says that it is the last, and the app calls [`cancel`](Self::cancel) once it has all.
    pub fn wrote_and_wants(&mut self, load: u64, from: u64, now: Now) -> Out {
        self.loads.wants(&mut self.hub, load, from);
        self.finish(now)
    }

    /// What came of [`Want::Reserve`]: the place of the unfinished file, or why there is none.
    pub fn reserved(&mut self, load: u64, place: Result<String, String>, now: Now) -> Out {
        self.loads.reserved(&mut self.hub, load, place);
        self.finish(now)
    }

    /// The answer to [`Want::Look`]: so many of the bytes are there. `None` if there is no file, or
    /// if it isn't sure whose it is.
    pub fn there(&mut self, load: u64, bytes: Option<u64>, now: Now) -> Out {
        self.loads.found(&mut self.hub, load, bytes);
        self.finish(now)
    }

    /// After the time in [`Out::wake`].
    pub fn tick(&mut self, now: Now) -> Out {
        if self.write_at.is_some_and(|at| at <= now.ticks) {
            self.write_down();
        }
        self.finish(now)
    }

    fn own(&self) -> String {
        format!("user:{}", self.hub.me)
    }

    fn online(&mut self, epoch: i64, now: Now) {
        self.hub.epoch = Some(epoch);
        self.hub.read_again();
        self.uploads.online();
        self.loads.online();
        self.saves.online();
        self.lists.online(&mut self.hub, now);
        self.sheets.online(&mut self.hub, now);
        self.docs.online(&mut self.hub, now);
        self.searches.online(&mut self.hub);
        self.google.online(&mut self.hub);
        self.refers.online(&mut self.hub);
        self.keeps.online(&mut self.hub, now);
        self.backs.online();
        self.hub.say(Say::Moving);
    }

    /// The server says whether something that is gone and still on screen can be read again.
    fn asked_back(&mut self, what: Gone, answer: Result<String, Failure>, now: Now) {
        match &what {
            Gone::File(id) => {
                if let Ok(opened) = parsed::<Opened>(answer)
                    && opened.file.deleted_at.is_none()
                {
                    return self.sheets.back(&mut self.hub, id, now);
                }
            }
            Gone::List(shelf) => {
                if let Ok(page) = parsed::<Page>(answer) {
                    if let Shelf::Channel(channel) = shelf
                        && self.lists.get(shelf).is_some()
                    {
                        // Its list is kept here again, until the channel is gone.
                        self.channels.insert(channel.clone());
                        self.soon(now);
                    }
                    return self.lists.back(&mut self.hub, shelf, page, now);
                }
            }
            Gone::Doc(id) => {
                if parsed::<OpenedGoogle>(answer).is_ok() {
                    return self.docs.back(&mut self.hub, id);
                }
            }
        }
        self.backs.refused(&what, now);
    }

    fn offline(&mut self, now: Now) {
        // It says so more than once while it tries again.
        if self.hub.epoch.take().is_none() {
            return;
        }
        self.lists.offline(&mut self.hub, now);
        self.sheets.offline(&mut self.hub, now);
        self.docs.offline(&mut self.hub, now);
        self.google.offline(&mut self.hub, now);
        self.hub.say(Say::Moving);
    }

    fn closed(&mut self, stream: &str, why: &str, now: Now) {
        if stream == WORKSPACE || stream == format!("files:{}", self.own()) {
            return self.all_gone();
        }
        if stream.starts_with("files:") {
            self.lists.closed(&mut self.hub, stream);
            if let Some(channel) = stream.strip_prefix("files:channel:").and_then(Id::new) {
                self.channels.remove(&channel);
            }
            self.soon(now);
        } else if let Some(file) = file_of(stream)
            && self.sheets.get(&file).is_some()
        {
            self.ended(&file, why, now);
        }
    }

    /// The account isn't in the workspace any more. The streams say so only to whoever follows them,
    /// and not after it happened while the app was closed. It can be called right after the start.
    pub fn leave(&mut self, now: Now) -> Out {
        self.all_gone();
        self.finish(now)
    }

    /// This person isn't in the workspace any more. Nothing of it stays here. What they typed and
    /// nobody has saved is offered to them, so files wait until the device has said what it has.
    fn all_gone(&mut self) {
        if !self.is_ready() {
            // The device can take long to say what it has. Nothing is on screen until then.
            if !std::mem::replace(&mut self.leaves, true) {
                self.lists.all_gone(&mut self.hub);
                self.searches.all_gone(&mut self.hub);
                self.google.all_gone(&mut self.hub);
                self.refers.all_gone();
                for file in self.sheets.ids() {
                    self.sheets.hide(&mut self.hub, &file, LEFT);
                }
                for doc in self.docs.ids() {
                    self.docs.hide(&mut self.hub, &doc, LEFT);
                }
            }
            return;
        }
        self.leaves = false;
        let waiting: Vec<String> = self.sheets.waiting().iter().map(keeps::stream).collect();
        for file in self.sheets.waiting() {
            self.sheets.hide(&mut self.hub, &file, LEFT);
            self.late.insert(file, LEFT.to_owned());
        }
        self.lists.all_gone(&mut self.hub);
        self.sheets.all_gone(&mut self.hub, LEFT);
        self.docs.all_gone(&mut self.hub, LEFT);
        self.searches.all_gone(&mut self.hub);
        self.uploads.all_gone(&mut self.hub);
        self.loads.all_gone(&mut self.hub);
        self.google.all_gone(&mut self.hub);
        self.saves.all.clear();
        self.passings.all_gone();
        self.refers.all_gone();
        let me = &self.hub.me;
        let mut streams = vec![format!("files:user:{me}"), WORK.to_owned()];
        let channels = std::mem::take(&mut self.channels);
        streams.extend(channels.iter().map(|id| format!("files:channel:{id}")));
        let kept = std::mem::take(&mut self.keeps.all);
        streams.extend(kept.iter().map(|entry| keeps::stream(&entry.file)));
        // What was typed in these is erased only once it has been read.
        streams.retain(|stream| !waiting.contains(stream));
        self.hub.purge(streams);
        self.hub.forget(Slot::new(self.own(), "drive/recent"));
        self.write_down();
    }

    /// What was unfinished before a restart goes on.
    fn resume(&mut self, text: &str, now: Now) {
        let waiting: Waiting = serde_json::from_str(text).unwrap_or_else(|_| {
            // Only an empty one says that there was nothing.
            if !text.is_empty() {
                self.hub.tell(DAMAGED);
            }
            Waiting::default()
        });
        self.missing = self.missing.saturating_sub(1);
        for file in &waiting.edited {
            self.sheets.resume(&mut self.hub, file);
        }
        for doc in &waiting.docs {
            self.docs.resume(&mut self.hub, doc);
        }
        // Whatever was read here since is newer.
        let mut kept = waiting.kept;
        kept.retain(|entry| self.keeps.get(&entry.file).is_none());
        kept.append(&mut self.keeps.all);
        self.keeps.all = kept;
        let there = &self.there;
        let is_there = |id: &Id| there.as_ref().is_none_or(|there| there.contains(id));
        let (still, gone): (BTreeSet<Id>, _) = waiting.channels.into_iter().partition(is_there);
        self.channels.extend(still);
        self.lose_channels(gone, now);
        if self.is_online() {
            self.keeps.online(&mut self.hub, now);
        }
        self.hub.say(Say::Kept);
        self.soon(now);
    }

    /// The records of all that was on its way before a restart.
    fn scanned(&mut self, texts: &[String], damaged: bool, now: Now) {
        self.missing = self.missing.saturating_sub(1);
        let read = |text: &String| serde_json::from_str::<Found>(text).ok();
        let mut all: Vec<Found> = texts.iter().filter_map(read).collect();
        if damaged || all.len() < texts.len() {
            self.hub.tell(DAMAGED);
        }
        // Somebody can have begun something new meanwhile, under a number from before.
        let taken: BTreeSet<u64> = self
            .uploads
            .numbers()
            .chain(self.loads.numbers())
            .chain(self.saves.all.iter().map(|save| save.number))
            .collect();
        let last = all.iter_mut().flat_map(|one| one.numbers()).map(|it| *it);
        self.hub.after(last.max().unwrap_or_default());
        let mut others: BTreeMap<u64, u64> = BTreeMap::new();
        let begun = (
            std::mem::take(&mut self.uploads.dirty),
            std::mem::take(&mut self.loads.dirty),
            std::mem::take(&mut self.saves.dirty),
        );
        for mut one in all {
            let mut is_there = true;
            for number in one.numbers() {
                if taken.contains(number) {
                    let hub = &mut self.hub;
                    *number = *others.entry(*number).or_insert_with(|| hub.number());
                    is_there = false;
                }
            }
            match one {
                Found::Up { mut upload, save } => {
                    upload.save = save.as_ref().map(|save| save.number);
                    self.uploads.restore(*upload, is_there);
                    if let Some(save) = save {
                        self.saves.restore(*save, is_there);
                    }
                }
                Found::Down(load) => self.loads.restore(&mut self.hub, *load, is_there),
                Found::Save(save) => self.saves.restore(*save, is_there),
            }
        }
        // Those with another number are written down before a new one takes their old place.
        self.flush();
        self.uploads.dirty.extend(begun.0);
        self.loads.dirty.extend(begun.1);
        self.saves.dirty.extend(begun.2);
        self.hub.say(Say::Moving);
        self.soon(now);
    }

    /// Writes down whatever has changed about an operation. Nothing of it leaves before that is
    /// on the disk.
    fn flush(&mut self) {
        for number in std::mem::take(&mut self.saves.dirty) {
            match self.saves.get(number) {
                Some(save) => match save.upload {
                    Some(upload) => {
                        self.uploads.dirty.insert(upload);
                    }
                    None => {
                        let version = self.hub.keep(work(number), &Record::Save(save));
                        self.saves.written(number, version);
                    }
                },
                None => {
                    self.hub.forget(work(number));
                }
            }
        }
        for number in std::mem::take(&mut self.uploads.dirty) {
            let kept = self.uploads.kept(number);
            let own = kept.and_then(|upload| upload.save);
            let version = match kept {
                Some(upload) => {
                    let save = own.and_then(|save| self.saves.get(save));
                    self.hub.keep(work(number), &Record::Up { upload, save })
                }
                None => self.hub.forget(work(number)),
            };
            self.uploads.written(number, version);
            if let Some(save) = own {
                self.saves.written(save, version);
            }
        }
        for number in std::mem::take(&mut self.loads.dirty) {
            let version = match self.loads.kept(number) {
                Some(load) => self.hub.keep(work(number), &Record::Down(load)),
                None => self.hub.forget(work(number)),
            };
            self.loads.written(number, version);
        }
    }

    /// Writes down what waits, a moment later, with all that comes meanwhile.
    fn soon(&mut self, now: Now) {
        self.write_at.get_or_insert(now.ticks + WRITE_MS);
    }

    fn write_down(&mut self) {
        self.write_at = None;
        // What was there before a restart would be lost.
        if !self.is_ready() {
            return;
        }
        let waiting = Waiting {
            kept: self.keeps.all.clone(),
            edited: self.sheets.edited(),
            docs: self.docs.edited(),
            channels: self.channels.clone(),
        };
        self.hub.keep(Slot::new(self.own(), SLOT), &waiting);
    }

    /// Looks at one file again, for the lists and views that have it.
    fn look(&mut self, file: &Id) {
        if self.is_online() {
            let question = aulora_api::files::Open { file: file.clone() };
            // Any list will do: all of them learn of it.
            self.hub
                .ask(question, Asked::Listed(Shelf::Mine, file.clone()));
        }
    }

    /// Tells every part what one of them has learned of a file.
    fn learn(&mut self, id: &Id, news: Learned, now: Now) {
        if let Some(file) = news.learned {
            self.know(&file, now);
        }
        if let Some(why) = news.ended {
            self.ended(id, &why, now);
        }
        if news.whole
            && let Some((file, conflicts, content)) = self.sheets.whole(id)
        {
            let (file, conflicts) = (file.clone(), conflicts.to_vec());
            let content = content.clone();
            let hub = &mut self.hub;
            if self.keeps.seen(hub, &file, &conflicts, Some(&content), now) {
                self.hub.say(Say::Kept);
                self.soon(now);
            }
        }
    }

    fn know(&mut self, file: &File, now: Now) {
        if file.deleted_at.is_none() {
            self.backs.soon(&Gone::File(file.id.clone()));
        }
        self.lists.learn(&mut self.hub, file, now);
        self.sheets.learn(&mut self.hub, file, now);
        self.searches.learn(&mut self.hub, &file.id, Some(file));
        self.refers.learn(&mut self.hub, file);
    }

    /// Nobody here may see this file any more, or it is deleted.
    fn lose(&mut self, file: &Id, now: Now) {
        self.lists.lose(&mut self.hub, file, now);
        self.searches.learn(&mut self.hub, file, None);
        self.loads.lose(&mut self.hub, file);
        self.passings.lose(&mut self.hub, file, GONE);
        self.refers.lose(&mut self.hub, file);
        if self.keeps.forget(&mut self.hub, file) {
            self.hub.purge(vec![keeps::stream(file)]);
            self.hub.say(Say::Kept);
            self.soon(now);
        }
    }

    /// The server says so. What this person typed into it and nobody has saved is offered to them.
    /// So nothing is erased before the device has said whether there is any.
    fn ended(&mut self, file: &Id, why: &str, now: Now) {
        if self.sheets.is_waiting(file) {
            self.sheets.hide(&mut self.hub, file, why);
            self.late.insert(file.clone(), why.to_owned());
            return;
        }
        self.sheets.gone(&mut self.hub, file, why);
        self.lose(file, now);
    }

    /// One file as it is now, or not at all.
    fn seen(
        &mut self,
        id: &Id,
        answer: Result<Opened, Failure>,
        now: Now,
    ) -> Result<File, Failure> {
        match &answer {
            Ok(opened) => self.know(&opened.file, now),
            Err(why) if crate::hub::is_gone(why) => self.ended(id, GONE, now),
            Err(_) => {}
        }
        answer.map(|opened| opened.file)
    }

    /// A number for what somebody did. If it couldn't even begin, they are told why.
    fn act(&mut self, result: Result<u64, String>) -> u64 {
        match result {
            Ok(act) => act,
            Err(why) => {
                let act = self.hub.number();
                Saves::refused(&mut self.hub, act, why);
                act
            }
        }
    }

    fn save(&mut self, work: Result<Work, String>, now: Now) -> (u64, Out) {
        // Nothing leaves before its record is on the disk, and one that is too large never gets there.
        let fits = |work: &Work| {
            let text = serde_json::to_string(work);
            text.is_ok_and(|text| text.len() <= MOST_WORK)
        };
        let result = work.and_then(|work| {
            let work = Some(work).filter(fits).ok_or(TOO_LARGE)?;
            Ok(self.saves.start(&mut self.hub, work))
        });
        let act = self.act(result);
        (act, self.finish(now))
    }

    fn came(&mut self, came: Came, now: Now) {
        let (save, saved) = match came {
            Came::Later => return,
            Came::Unchanged(save) => {
                let act = save.number;
                let result = Ok(());
                self.hub.say(Say::Acted { act, result });
                return;
            }
            Came::Refused(save, why) => {
                if !self
                    .uploads
                    .saved(&mut self.hub, save.number, Err(why.clone()))
                {
                    Saves::refused(&mut self.hub, save.number, why);
                }
                if let Some(sheet) = self.sheets.get_mut(&save.file) {
                    sheet.went(save.number, None);
                }
                // Mostly somebody was faster, and the views show that then.
                self.sheets.event(&mut self.hub, &save.file, now);
                return;
            }
            Came::Saved(save, saved) => (save, saved),
        };
        let (act, file) = (save.number, save.file);
        if let Some(sheet) = self.sheets.get_mut(&file) {
            let current = saved.conflict.is_none().then_some(saved.revision);
            sheet.went(act, Some(current.ok_or(())));
        }
        self.uploads.saved(&mut self.hub, act, Ok(file.clone()));
        self.sheets.event(&mut self.hub, &file, now);
        self.look(&file);
        if let Some(fork) = &saved.fork {
            self.look(fork);
        }
        self.hub.say(Say::Saved { act, file, saved });
    }

    fn route(&mut self, asked: Asked, answer: Result<String, Failure>, now: Now) {
        let hub = &mut self.hub;
        match asked {
            Asked::List(shelf) => self.lists.page(hub, &shelf, true, parsed(answer), now),
            Asked::More(shelf) => self.lists.page(hub, &shelf, false, parsed(answer), now),
            Asked::Listed(shelf, file) => {
                let found = self.seen(&file, parsed(answer), now);
                self.lists.listed(&mut self.hub, &shelf, &file, found, now);
            }
            Asked::Search { view, round } => {
                self.searches.found(hub, view, round, parsed(answer), now);
            }
            Asked::Open(file) => {
                let news = self.sheets.opened(hub, &file, parsed(answer), now);
                self.learn(&file, news, now);
            }
            Asked::Back(what) => self.asked_back(what, answer, now),
            Asked::Conflicts(file) => self.sheets.conflicts(hub, &file, parsed(answer)),
            Asked::History(file) => self.sheets.versions(hub, &file, parsed(answer)),
            Asked::View { file, revision } => {
                let news = self
                    .sheets
                    .viewed(hub, &file, revision, parsed(answer), now);
                self.learn(&file, news, now);
            }
            Asked::Edit(file) => {
                let news = self.sheets.edited_answer(hub, &file, parsed(answer), now);
                self.learn(&file, news, now);
                self.soon(now);
            }
            Asked::Link { file, link } => self.sheets.linked(hub, &file, &link, parsed(answer)),
            Asked::Decide { act, file, link } => {
                let result = parsed::<()>(answer).map_err(|why| refusal(&why));
                let order = aulora_api::files::GetLink { link: link.clone() };
                hub.send(order, Asked::Link { file, link });
                hub.say(Say::Acted { act, result });
            }
            Asked::Save(number) => {
                if let Some(came) = self.saves.answered(hub, number, answer, now) {
                    self.came(came, now);
                }
            }
            Asked::Progress { upload, round } => {
                let of = (upload, round);
                self.uploads.progress(hub, of, parsed(answer), now);
            }
            Asked::Put {
                upload,
                round,
                index,
            } => self.uploads.put(hub, (upload, round, index), answer, now),
            Asked::Size(load) => self.loads.measured(hub, load, parsed(answer), now),
            Asked::Address(load) => self.loads.address(hub, load, parsed(answer), now),
            // Those come by another way.
            Asked::Bytes { .. } => {}
            Asked::Sweep(batch) => self.loads.swept(hub, batch, parsed(answer)),
            Asked::Readable(asked) => {
                // If nobody answers, the next connection asks again.
                let left = parsed::<Vec<Id>>(answer).unwrap_or_else(|_| asked.clone());
                for file in asked.iter().filter(|file| !left.contains(file)) {
                    self.ended(file, GONE, now);
                }
            }
            Asked::Check(file) => self.checked(&file, parsed(answer), now),
            Asked::KeepView(file) => match parsed::<aulora_api::files::Viewed>(answer) {
                Ok(view) => {
                    if self.keeps.viewed(hub, &file, view, now) {
                        self.hub.say(Say::Kept);
                    }
                    self.soon(now);
                }
                Err(_) => self.keeps.failed(hub),
            },
            Asked::Connections => self.google.connections(hub, parsed(answer)),
            Asked::GoogleFiles => self.google.listed(hub, parsed(answer)),
            Asked::Picked => self.google.picked(hub, parsed(answer)),
            Asked::Terms => self.google.said_terms(hub, parsed(answer)),
            Asked::DriveHistory(file) => self.google.said_history(hub, file, parsed(answer)),
            Asked::Affected => self.google.previewed(hub, parsed(answer)),
            Asked::Notices => self.google.noticed(hub, parsed(answer)),
            Asked::AddGoogle(act) => {
                let result = parsed::<aulora_api::files::GoogleFile>(answer);
                self.google.came(hub, act, result.map(drop));
            }
            Asked::Linked(act) => {
                self.google.came(hub, act, parsed::<Id>(answer).map(drop));
            }
            Asked::OpenDoc(doc) => self.docs.opened(hub, &doc, parsed(answer), now),
            Asked::ReadDoc { doc, round } => {
                self.docs.read(hub, &doc, round, parsed(answer), now);
                self.soon(now);
            }
            Asked::Known { doc, round } => {
                self.docs.known(hub, &doc, round, parsed(answer), now);
                self.soon(now);
            }
            Asked::Cells { doc, round } => {
                self.docs.cells(hub, &doc, round, parsed(answer), now);
            }
            Asked::Overview { doc, round } => {
                self.docs.overview(hub, &doc, round, parsed(answer));
            }
            Asked::Referred(file) => {
                let _ = self.seen(&file, parsed(answer), now);
            }
            Asked::Tells(act) => {
                let file = self.passings.file(act).cloned();
                let newest = file.and_then(|file| self.known(&file).map(|file| file.revision));
                let hub = &mut self.hub;
                if let Some(passing) = self.passings.told(hub, act, parsed(answer), newest) {
                    self.pass(act, passing, Take::AsItIs);
                }
            }
            Asked::EditDoc(doc) => {
                self.docs.edited_answer(hub, &doc, parsed(answer), now);
                self.soon(now);
            }
        }
    }

    fn checked(&mut self, file: &Id, answer: Result<Opened, Failure>, now: Now) {
        match &answer {
            Ok(opened) => {
                let there = opened.file.deleted_at.is_none().then_some(opened);
                self.keeps.checked(&mut self.hub, file, there, now);
            }
            Err(why) if crate::hub::is_gone(why) => {
                self.keeps.checked(&mut self.hub, file, None, now);
            }
            Err(_) => return self.keeps.failed(&mut self.hub),
        }
        let deleted = matches!(&answer, Ok(opened) if opened.file.deleted_at.is_some());
        if deleted {
            self.lose(file, now);
        } else {
            let _ = self.seen(file, answer, now);
        }
    }

    /// Everything that is due, and then what the caller has to do.
    fn finish(&mut self, now: Now) -> Out {
        let hub = &mut self.hub;
        self.lists.tick(hub, now);
        self.searches.tick(hub, now);
        self.sheets.pump(hub, now);
        self.docs.pump(hub, now);
        for (upload, work) in self.uploads.pump(hub, now) {
            let save = hub.number();
            self.saves.start_as(save, Some(upload), work);
            self.uploads.saving(upload, save);
        }
        self.loads.pump(hub, now);
        self.saves.begin(hub, now);
        if self.is_ready() {
            self.flush();
        }
        self.saves.leave(&mut self.hub, now);
        // A restart has to know at once which files to look into.
        let edited = (self.sheets.edited(), self.docs.edited());
        if self.is_ready() && edited != self.edited {
            self.edited = edited;
            self.write_down();
        }
        if let Some(at) = self.write_at {
            self.hub.wake(at);
        }
        let files = self.sheets.missed().chain(self.lists.missed());
        let gone = files.chain(self.docs.missed()).collect();
        self.backs.pump(&mut self.hub, gone, now);
        self.hub.finish(now)
    }
}

fn file_of(stream: &str) -> Option<Id> {
    stream.strip_prefix("file:").and_then(Id::new)
}
