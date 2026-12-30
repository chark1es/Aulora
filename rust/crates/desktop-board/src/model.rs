//! The boards of one account, for all of its tabs and windows. `aulora-boards` decides what
//! happens. This carries it out over what the app gives to features.

use std::{
    collections::{BTreeMap, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use aulora_account::{Accounts, Now as Clock};
use aulora_api::{
    Id,
    attachments::{Get, PART},
};
use aulora_boards::{Boards, Cabinet, Carrier, FileInfo, Now, Out, Post, Read, Rescued, Say, Step};
use aulora_client_chat::outbox::Posted;
use aulora_feature::Access;
use aulora_local_files::disk::{self, Chosen};
use gpui::{
    App, AppContext as _, AsyncApp, Context, Entity, EventEmitter, Global, SharedString,
    Subscription, Task, WeakEntity,
};

const NOT_SAVED: &str = "This file couldn’t be saved there.";
const NOT_LOADED: &str = "This file couldn’t be loaded. Try again.";
/// How often a part of a file is asked for again. Its address ends after some minutes.
const TRIES: u32 = 3;

/// How a file is being saved to this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    Going { done: u64, all: u64 },
    Done,
    Failed(SharedString),
}

/// Something for the views, as `aulora-boards` said it.
pub struct Said(pub Say);

impl EventEmitter<Said> for Model {}

pub struct Model {
    access: Access,
    /// Nothing without the account.
    carrier: Option<Carrier>,
    cabinet: Arc<Mutex<Cabinet>>,
    /// Until something has to be done again.
    _wake: Option<Task<()>>,
    /// Files on their way to this computer, or there.
    saving: BTreeMap<Id, Saving>,
    /// Words that can't be saved any more, until someone has dealt with them.
    rescued: Vec<Rescued>,
    /// What the outbox had when it was last different.
    posted: Vec<Posted>,
    _hears: [Subscription; 4],
}

/// The model of each account that has one, by its number.
#[derive(Default)]
struct Known(HashMap<u64, WeakEntity<Model>>);
impl Global for Known {}

/// Stands for what someone wrote on the boards of this account and the server doesn't have, also
/// without a tab. Another number after each change. It opens nothing: what nobody has looked at
/// since the start is only in the store, and [`has_unsaved`](aulora_boards::has_unsaved) finds
/// it.
pub fn unsaved_mark(account: u64, cx: &App) -> Option<u64> {
    let model = cx.try_global::<Known>()?.0.get(&account)?.upgrade()?;
    model.read(cx).unsaved_mark(cx)
}

/// The same for what only the memory has. Ask after [`aulora_feature::rest`], and once the store is
/// done with it.
pub fn unwritten_mark(account: u64, cx: &App) -> Option<u64> {
    let model = cx.try_global::<Known>()?.0.get(&account)?.upgrade()?;
    let model = model.read(cx);
    let written = model.boards(cx).and_then(Boards::unwritten_mark);
    if written.is_none() && model.rescued.is_empty() {
        return None;
    }
    let mut mark = DefaultHasher::new();
    written.hash(&mut mark);
    for one in &model.rescued {
        (&one.what, &one.text).hash(&mut mark);
    }
    Some(mark.finish())
}

/// The words themselves, for copying. Also if the session has just ended.
pub fn unwritten_words(account: u64, cx: &App) -> Vec<String> {
    let known = cx
        .try_global::<Known>()
        .and_then(|known| known.0.get(&account));
    let Some(model) = known.and_then(WeakEntity::upgrade) else {
        return vec![];
    };
    let model = model.read(cx);
    let boards = model.carrier.as_ref().map(Carrier::boards);
    let words = boards.map(Boards::unwritten_words).unwrap_or_default();
    let rescued = model.rescued.iter().map(|own| own.text.clone());
    words.into_iter().chain(rescued).collect()
}

impl Model {
    /// The one of this account, which every tab shares.
    pub fn of(access: &Access, cx: &mut App) -> Entity<Self> {
        let own = access.clone();
        let model = access.share("boards", cx, move |cx| Self::new(own, cx));
        let known = &mut cx.default_global::<Known>().0;
        known.retain(|_, model| model.upgrade().is_some());
        known.insert(access.number(), model.downgrade());
        model
    }

    /// With the words that have no place any more, until someone has dealt with them.
    fn unsaved_mark(&self, cx: &App) -> Option<u64> {
        let written = self.boards(cx).and_then(Boards::unsaved_mark);
        if written.is_none() && self.rescued.is_empty() {
            return None;
        }
        let mut mark = DefaultHasher::new();
        written.hash(&mut mark);
        for one in &self.rescued {
            (&one.what, &one.text).hash(&mut mark);
        }
        Some(mark.finish())
    }

    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let hears = access.hear(cx, |this: &mut Self, told, cx| {
            this.drive(cx, |carrier, accounts, now| {
                carrier.told(accounts, told, now)
            });
        });
        let watches = access.watch(cx, Self::look_at_outbox);
        // Typing waits for a pause before it is written down.
        let rests = access.on_rest(cx, |this, cx| this.with(cx, Boards::pause));
        // The system can end the app without that.
        let quits = cx.on_app_quit(|this: &mut Self, cx| {
            this.with(cx, Boards::pause);
            // After all that was asked of the store before.
            let done = this.access.store(|_| (), cx);
            async move {
                done.await;
            }
        });
        let mut this = Self {
            access,
            carrier: None,
            cabinet: Arc::default(),
            _wake: None,
            saving: BTreeMap::new(),
            rescued: vec![],
            posted: vec![],
            _hears: [hears, watches, rests, quits],
        };
        let number = this.access.number();
        let made = this.access.run(cx, |accounts, now| {
            match Carrier::new(accounts, number, now) {
                Some((carrier, mut step)) => {
                    let dos = std::mem::take(&mut step.dos);
                    (Some((carrier, step)), dos)
                }
                None => (None, vec![]),
            }
        });
        if let Some((carrier, step)) = made.flatten() {
            this.carrier = Some(carrier);
            this.follow(step, cx);
        }
        this.look_at_outbox(cx);
        this
    }

    pub fn access(&self) -> &Access {
        &self.access
    }

    /// Everything there is to show. Nothing once nobody is signed in there any more.
    pub fn boards(&self, cx: &App) -> Option<&Boards> {
        self.access.workspace(cx)?;
        self.carrier.as_ref().map(Carrier::boards)
    }

    /// The clocks, as the shared rules want them.
    pub fn now(&self, cx: &App) -> Now {
        Now {
            ticks: self.access.now(cx).ticks,
            server: self.access.server_time(cx),
        }
    }

    /// What someone is called, and `…` until that is known.
    pub fn name(&self, person: &Id, cx: &App) -> SharedString {
        let account = self.access.workspace(cx);
        let name = account.map_or("…", |account| account.lists.called(person));
        name.to_owned().into()
    }

    /// Whether something would be lost if the app ended now.
    pub fn busy(&self, cx: &App) -> bool {
        self.boards(cx).is_some_and(Boards::is_busy)
    }

    pub fn rescued(&self) -> &[Rescued] {
        &self.rescued
    }

    /// Someone has copied them, or doesn't need them.
    pub fn forget_rescued(&mut self, cx: &mut Context<Self>) {
        self.rescued.clear();
        cx.notify();
    }

    /// Does something with the boards.
    pub fn with(&mut self, cx: &mut Context<Self>, call: impl FnOnce(&mut Boards, Now) -> Out) {
        self.drive(cx, |carrier, accounts, now| {
            carrier.with(accounts, now, call)
        });
    }

    fn drive(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Carrier, &mut Accounts, Clock) -> Step,
    ) {
        if self.access.workspace(cx).is_none() {
            // Nobody is signed in there any more, so nothing of it may stay. If they only have to
            // sign in again, their drafts are there then.
            if let Some(mut carrier) = self.carrier.take() {
                let jobs = self.access.run(cx, |accounts, now| {
                    let step = carrier.with(accounts, now, Boards::pause);
                    (step.jobs, step.dos)
                });
                self.keep(jobs.unwrap_or_default(), cx);
            }
            self._wake = None;
            self.rescued.clear();
            self.saving.clear();
            return cx.notify();
        }
        let Some(carrier) = &mut self.carrier else {
            return;
        };
        let step = self.access.run(cx, |accounts, now| {
            let mut step = call(carrier, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        if let Some(step) = step {
            self.follow(step, cx);
        }
    }

    /// Does everything of a step but its requests, which are on their way already.
    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        if !step.jobs.is_empty() {
            self.keep(step.jobs, cx);
        }
        for post in step.posts {
            self.post(post, cx);
        }
        for read in step.reads {
            self.read(read, cx);
        }
        for say in step.says {
            if let Say::Rescue(words) = &say {
                self.rescued.extend(words.iter().cloned());
            }
            cx.emit(Said(say));
        }
        self._wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let after = Duration::from_millis(after);
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| this.drive(cx, Carrier::tick));
            })
        });
        cx.notify();
    }

    /// New cards and comments go the way of messages, which survives a crash.
    fn post(&self, post: Post, cx: &mut Context<Self>) {
        match post {
            Post::New(posting) => {
                let id = posting.id.clone();
                let stored = self.access.order(posting, cx);
                cx.spawn(async move |this, cx| {
                    let result = stored.await;
                    let _ = this.update(cx, |this, cx| {
                        this.with(cx, |boards, now| boards.written(&id, result, now));
                    });
                })
                .detach();
            }
            Post::Again(id) => self.access.try_again(id, cx),
            Post::GiveUp(id) => self.access.give_up(id, cx),
        }
    }

    fn look_at_outbox(&mut self, cx: &mut Context<Self>) {
        let posted = self.access.posted(cx);
        if self.posted != posted {
            self.posted = posted.to_vec();
            let posted = self.posted.clone();
            self.with(cx, |boards, now| boards.posted(&posted, now));
        }
    }

    /// Hands work to the thread of the store.
    fn keep(&self, jobs: Vec<aulora_boards::Job>, cx: &mut Context<Self>) {
        let cabinet = self.cabinet.clone();
        let without: Vec<_> = jobs.iter().filter_map(|job| job.without_store()).collect();
        let done = self.access.store(
            move |store| {
                let mut cabinet = cabinet.lock().unwrap_or_else(PoisonError::into_inner);
                let backs = jobs.into_iter().filter_map(|job| cabinet.run(store, job));
                backs.collect::<Vec<_>>()
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            // A device that can't keep anything still shows what the server says.
            let backs = done.await.unwrap_or(without);
            for back in backs {
                let _ = this.update(cx, |this, cx| {
                    this.drive(cx, |carrier, accounts, now| {
                        carrier.back(accounts, back, now)
                    });
                });
            }
        })
        .detach();
    }

    // Files.

    /// Reads a part of a file that someone added, away from the interface.
    fn read(&self, read: Read, cx: &mut Context<Self>) {
        let wanted = read.clone();
        let part =
            cx.background_spawn(
                async move { disk::read(&wanted.source, wanted.variant, wanted.bytes) },
            );
        cx.spawn(async move |this, cx| {
            let bytes = part.await;
            let _ = this.update(cx, |this, cx| {
                this.with(cx, |boards, now| boards.read(read, bytes, now));
            });
        })
        .detach();
    }

    /// Puts files of this computer on a card, without the place where they were taken. If that
    /// can't be taken out, the card asks before anything leaves.
    pub fn attach(&mut self, card: &Id, mut paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // Before any of them is read.
        let places = self.boards(cx).map(|boards| boards.file_places(card));
        if let Some(places) = places.filter(|places| *places < paths.len()) {
            paths.truncate(places);
            cx.emit(Said(Say::Tell(aulora_boards::too_many_files())));
        }
        for path in paths {
            let card = card.clone();
            let chosen = cx.background_spawn(async move { disk::pick(&path) });
            cx.spawn(async move |this, cx| {
                let chosen = chosen.await;
                let _ = this.update(cx, |this, cx| match chosen {
                    Ok(Chosen { picked, asks }) => this.with(cx, |boards, now| {
                        let (_, out) = boards.attach(&card, picked, asks, now);
                        out
                    }),
                    Err(why) => cx.emit(Said(Say::Tell(why))),
                });
            })
            .detach();
        }
    }

    pub fn saving(&self, file: &Id) -> Option<&Saving> {
        self.saving.get(file)
    }

    fn saves(&mut self, file: &Id, how: Saving, cx: &mut Context<Self>) {
        self.saving.insert(file.clone(), how);
        cx.notify();
    }

    /// Saves a file of a card where someone chose.
    pub fn save(&mut self, file: &FileInfo, target: PathBuf, cx: &mut Context<Self>) {
        let (id, all) = (file.id.clone(), file.size);
        self.saves(&id, Saving::Going { done: 0, all }, cx);
        cx.spawn(async move |this, cx| {
            let how = match saved(&this, &id, all, target, cx).await {
                Ok(()) => Saving::Done,
                Err(why) => Saving::Failed(why.into()),
            };
            let _ = this.update(cx, |this, cx| this.saves(&id, how, cx));
        })
        .detach();
    }
}

/// Loads a file part by part, and never has more than one of them in memory.
async fn saved(
    model: &WeakEntity<Model>,
    id: &Id,
    all: u64,
    target: PathBuf,
    cx: &mut AsyncApp,
) -> Result<(), &'static str> {
    let begun = cx.background_spawn(async move { disk::Save::begin(target) });
    let mut save = begun.await.map_err(|_| NOT_SAVED)?;
    let mut address: Option<String> = None;
    let (mut from, mut tries) = (0, 0);
    while from < all {
        let to = (from + PART).min(all);
        let asks = model.update(cx, |model, cx| {
            let access = model.access.clone();
            match &address {
                Some(address) => Ok(access.fetch(address, Some(from..to), cx)),
                None => Err(access.ask(
                    &Get {
                        ids: vec![id.clone()],
                    },
                    cx,
                )),
            }
        });
        let bytes = match asks.map_err(|_| NOT_LOADED)? {
            Ok(part) => part.await.ok().filter(|bytes| !bytes.0.is_empty()),
            Err(asked) => {
                let found = asked.await.map_err(|_| NOT_LOADED)?;
                let found = found.into_iter().next().ok_or(NOT_LOADED)?;
                address = Some(found.url);
                continue;
            }
        };
        let Some(bytes) = bytes else {
            // The address can be too old by now.
            (address, tries) = (None, tries + 1);
            if tries > TRIES {
                return Err(NOT_LOADED);
            }
            continue;
        };
        (from, tries) = (from + bytes.0.len() as u64, 0);
        let wrote = cx.background_spawn(async move { save.write(&bytes.0).map(|()| save) });
        save = wrote.await.map_err(|_| NOT_SAVED)?;
        let done = Saving::Going { done: from, all };
        let shown = model.update(cx, |model, cx| model.saves(id, done, cx));
        shown.map_err(|_| NOT_LOADED)?;
    }
    let done = cx.background_spawn(async move { save.finish() });
    done.await.map_err(|_| NOT_SAVED)
}
