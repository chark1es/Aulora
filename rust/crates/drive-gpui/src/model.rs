//! The files of one account, for all of its tabs and windows. `aulora-drive` decides everything.
//! This carries it out: requests through the account, the store in its thread, and the disk away
//! from the interface's thread.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use aulora_account::{Account, Accounts, Now as Clock, Standing};
use aulora_api::{
    Id,
    attachments::{Place, Start, Variant},
    files::{FilePlace, Person, Shelf},
};
use aulora_client_files::viewer::{Can, Pdf};
use aulora_drive::{
    Disk, Drive, Keeper, Now, Out, Part, Runner, Say, Step, To, Unfinished, others_read,
};
use aulora_feature::{Access, Sending};
use aulora_local_files::{
    disk,
    download::{self, Got, Written},
    picture,
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, RenderImage, SharedString,
    Subscription, Task,
};

use crate::{
    adding::{Adding, Batch, Chosen, Goal, gather},
    album::Album,
    plays::Open,
};

/// This app has editors, and the server draws pages of a PDF for it.
const CAN: Can = Can {
    edit: true,
    pdf: Pdf::Server,
};
/// A picture is drawn no larger than that.
const MOST_SIDE: u32 = 4096;
/// The largest file that a view takes into memory.
pub const MOST_SHOWN: i64 = 60 * 1024 * 1024;
pub(crate) const CLOSED: &str = "You aren’t signed in here any more.";
const NOT_WRITTEN: &str = "This file couldn’t be saved here. Is there enough space?";

/// Something that a view may have to follow.
#[derive(Clone, Debug)]
pub struct Heard(pub Say);
impl EventEmitter<Heard> for Files {}

/// Somebody looks for [`Files::phrase`] with the window's own search.
pub struct Sought;
impl EventEmitter<Sought> for Files {}

/// Jump keeps the list of recent files for so long after it was last open. While it is open, the
/// server is asked for it again and again.
const JUMP_FOR: Duration = Duration::from_secs(120);
/// It is drawn many times a second.
const JUMP_AGAIN_MS: u64 = 10_000;

/// A picture for a view.
#[derive(Clone)]
pub enum Picture {
    Loading,
    Here(Arc<RenderImage>),
    Failed,
}

/// The windows keep what they have drawn, until somebody says that it is gone.
pub fn let_go(gone: impl IntoIterator<Item = Picture>, cx: &mut App) {
    for picture in gone {
        if let Picture::Here(picture) = picture {
            cx.drop_image(picture, None);
        }
    }
}

pub struct Files {
    access: Access,
    /// Nothing if nobody is signed in there any more.
    runner: Option<Runner>,
    /// It works in the store's thread.
    keeper: Arc<Mutex<Keeper>>,
    wake: Option<Task<()>>,
    /// Bytes for views, until all of them are there, by the number of the download.
    shown: HashMap<u64, Vec<u8>>,
    /// Pictures that somebody looks at, by the number of the view.
    pictures: HashMap<u64, Picture>,
    /// The same for films and sounds.
    pub(crate) plays: HashMap<u64, Open>,
    last_view: u64,
    /// What the window's search looks for.
    phrase: Option<SharedString>,
    /// Jump has the recent files since then, until this ends.
    jumps: Option<(u64, Task<()>)>,
    /// All that there were when the files heard of them last.
    channels: Option<Vec<Id>>,
    /// The account isn't in the workspace any more, and the files know it.
    has_left: bool,
    _follows: [Subscription; 4],
}

/// The files of each account that has had them open, by its number. They stay while the account
/// does, so that uploads and what isn't saved go on without a tab.
#[derive(Default)]
struct Known(HashMap<u64, Entity<Files>>);
impl Global for Known {}

/// Those of this account, if somebody has had them open.
pub fn known(number: u64, cx: &App) -> Option<Entity<Files>> {
    cx.try_global::<Known>()?.0.get(&number).cloned()
}

/// Every view of an account's files shares one.
pub fn files(access: &Access, cx: &mut App) -> Entity<Files> {
    if let Some(files) = known(access.number(), cx) {
        return files;
    }
    let own = access.clone();
    let files = access.share("files", cx, move |cx| Files::new(own, cx));
    if access.workspace(cx).is_some() {
        let known = &mut cx.default_global::<Known>().0;
        known.insert(access.number(), files.clone());
    }
    files
}

/// Jump asks for the recent files while it is drawn. They come behind it.
pub fn need_recent(access: &Access, cx: &App) {
    let now = access.now(cx).ticks;
    let is_new = |files: Entity<Files>| {
        let asked = files.read(cx).jumps.as_ref().map(|jumps| jumps.0);
        asked.is_some_and(|asked| now < asked + JUMP_AGAIN_MS)
    };
    if known(access.number(), cx).is_some_and(is_new) {
        return;
    }
    let access = access.clone();
    cx.spawn(async move |cx| {
        cx.update(|cx| files(&access, cx).update(cx, Files::keep_recent));
    })
    .detach();
}

/// What of this account is lost if the app ends now, in one sentence.
pub fn is_changing(number: u64, cx: &App) -> Option<&'static str> {
    let files = known(number, cx)?;
    let drive = files.read(cx).drive(cx)?;
    if !drive.rescued().is_empty() {
        return Some("Words that you typed couldn’t be saved. Drive still has them for you.");
    }
    if drive.is_unkept() {
        return Some("This computer couldn’t keep a change to a file, and it isn’t saved yet.");
    }
    drive
        .has_changes()
        .then_some("A change to a file is still on its way.")
}

impl Files {
    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let follows = [
            access.hear(cx, |this, told, cx| {
                this.run(cx, |runner, accounts, now| {
                    ((), runner.told(accounts, told, now))
                });
            }),
            access.watch(cx, |this, cx| {
                this.look(cx);
                cx.notify();
            }),
            // What somebody typed during an earlier write is with the store before the app ends.
            access.on_rest(cx, |this, cx| this.call(cx, Drive::rest)),
            // The system can end the app without that.
            cx.on_app_quit(|this: &mut Self, cx| {
                this.call(cx, Drive::rest);
                let done = this.access.store(|_| (), cx);
                async move {
                    done.await;
                }
            }),
        ];
        let number = access.number();
        let me = access
            .workspace(cx)
            .map(|account| account.kept.user.clone());
        let started = me.and_then(|me| {
            access.run(cx, |accounts, now| {
                let (runner, mut step) = Runner::new(accounts, number, me, CAN, now);
                let dos = std::mem::take(&mut step.dos);
                ((runner, step), dos)
            })
        });
        let (runner, step) = started.unzip();
        let mut this = Self {
            access,
            runner,
            keeper: Arc::default(),
            wake: None,
            shown: HashMap::new(),
            pictures: HashMap::new(),
            plays: HashMap::new(),
            last_view: 0,
            phrase: None,
            jumps: None,
            channels: None,
            has_left: false,
            _follows: follows,
        };
        if let Some(step) = step {
            this.follow(step, cx);
            // It can have happened while the app was closed.
            this.look(cx);
        }
        this
    }

    /// For a part that asks the server itself, such as the pages of a PDF.
    pub fn access(&self) -> &Access {
        &self.access
    }

    pub fn account<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        self.access.workspace(cx)
    }

    /// Nothing once nobody is signed in there any more. Then nothing of it may stay on screen.
    pub fn drive(&self, cx: &App) -> Option<&Drive> {
        self.account(cx)?;
        self.runner.as_ref().map(Runner::drive)
    }

    /// Also once the session is over, because its words are still here then.
    pub(crate) fn unwritten_words(&self) -> Vec<String> {
        let drive = self.runner.as_ref().map(Runner::drive);
        drive.map(Drive::unwritten_words).unwrap_or_default()
    }

    pub fn server_time(&self, cx: &App) -> i64 {
        self.access.server_time(cx)
    }

    /// Finds out what these people are called.
    pub fn meet(&self, people: Vec<Id>, cx: &mut Context<Self>) {
        let access = self.access.clone();
        // The accounts can be what is speaking right now.
        cx.defer(move |cx| access.meet(people, cx));
    }

    /// The workspace's channels may be others now, and lists of those that are gone are erased. So
    /// is everything once the account isn't in the workspace any more.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.account(cx) else {
            let number = self.access.number();
            self.jumps = None;
            // This is one of them.
            cx.defer(move |cx| {
                cx.default_global::<Known>().0.remove(&number);
            });
            return;
        };
        let has_left = account.lists.standing() == Standing::Outside;
        // Before all of them are here, one can only be missing because it is on its way.
        let is_same = !account.lists.has_all_channels()
            || self.channels.as_ref().is_some_and(|own| {
                let ids = account.lists.channels().map(|channel| &channel.id);
                ids.eq(own)
            });
        if !is_same {
            let channels: Vec<_> = account.lists.channels().cloned().collect();
            self.channels = Some(channels.iter().map(|own| own.id.clone()).collect());
            self.call(cx, |drive, now| drive.channels(&channels, now));
        }
        if has_left && !self.has_left {
            self.call(cx, |drive, now| drive.leave(now));
        }
        self.has_left = has_left;
    }

    // Everything goes through these.

    fn run<R>(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Runner, &mut Accounts, Clock) -> (R, Step),
    ) -> Option<R> {
        let runner = self.runner.as_mut()?;
        let (result, step) = self.access.run(cx, |accounts, now| {
            let (result, mut step) = call(runner, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            ((result, step), dos)
        })?;
        self.follow(step, cx);
        Some(result)
    }

    /// Lets a view do something.
    pub fn call(&mut self, cx: &mut Context<Self>, call: impl FnOnce(&mut Drive, Now) -> Out) {
        self.run(cx, |runner, accounts, now| {
            ((), runner.call(accounts, now, call))
        });
    }

    /// The same for what gives something else too, such as a number.
    pub fn with<R>(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Drive, Now) -> (R, Out),
    ) -> Option<R> {
        self.run(cx, |runner, accounts, now| runner.with(accounts, now, call))
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        for job in step.jobs {
            let keeper = self.keeper.clone();
            // Without an answer nothing leaves, and nobody would hear why.
            let lost = job.lost();
            let done = self.access.store(
                move |store| {
                    let mut keeper = keeper.lock().unwrap_or_else(PoisonError::into_inner);
                    keeper.run(store, job)
                },
                cx,
            );
            cx.spawn(async move |this, cx| {
                if let Some(back) = done.await.unwrap_or(lost) {
                    let _ = this.update(cx, |this, cx| {
                        this.run(cx, |runner, accounts, now| {
                            ((), runner.back(accounts, back, now))
                        });
                    });
                }
            })
            .detach();
        }
        for work in step.disk {
            self.touch(work, cx);
        }
        let changed = !step.says.is_empty();
        if step.says.contains(&Say::Moving) {
            self.miss_views(cx);
        }
        for say in step.says {
            cx.emit(Heard(say));
        }
        self.wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let after = Duration::from_millis(after);
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| {
                    this.run(cx, |runner, accounts, now| ((), runner.tick(accounts, now)));
                });
            })
        });
        // Views ask for more when they are told, so telling them of nothing would never end.
        if changed {
            cx.notify();
        }
    }

    // The disk.

    fn touch(&mut self, work: Disk, cx: &mut Context<Self>) {
        match work {
            Disk::Read(read) => {
                let (source, bytes) = (read.source.clone(), read.bytes.clone());
                let executor = cx.background_executor();
                let found =
                    executor.spawn(async move { disk::read(&source, Variant::Original, bytes) });
                cx.spawn(async move |this, cx| {
                    let found = found.await;
                    let _ = this.update(cx, |this, cx| {
                        this.run(cx, |runner, accounts, now| {
                            ((), runner.read(accounts, &read, found, now))
                        });
                    });
                })
                .detach();
            }
            Disk::Write(part) => self.write(part, cx),
            Disk::Reserve { load, to, name } => {
                let executor = cx.background_executor();
                let place = executor.spawn(async move { reserve(&to, &name) });
                cx.spawn(async move |this, cx| {
                    let place = place.await.map_err(|_| NOT_WRITTEN.to_owned());
                    let _ = this.update(cx, |this, cx| {
                        this.call(cx, |drive, now| drive.reserved(load, place, now));
                    });
                })
                .detach();
            }
            Disk::Look { load, there } => {
                let executor = cx.background_executor();
                let found =
                    executor.spawn(async move { download::written(&there.place, got(&there)) });
                cx.spawn(async move |this, cx| {
                    let bytes = found.await;
                    let _ = this.update(cx, |this, cx| {
                        this.call(cx, |drive, now| drive.there(load, bytes, now));
                    });
                })
                .detach();
            }
            // A chosen file is read where it is, and there is no copy of it.
            Disk::Free(_) => {}
            Disk::Drop(there) => {
                let executor = cx.background_executor();
                let forget = async move {
                    // At worst an unfinished file stays, with a name that says so.
                    let _ = download::forget(&there.place, got(&there));
                };
                executor.spawn(forget).detach();
            }
        }
    }

    fn write(&mut self, part: Part, cx: &mut Context<Self>) {
        let load = part.load;
        if let To::View(view) = part.to {
            if self.takes_part(view, &part, cx) {
                return;
            }
            return self.show(view, part, cx);
        }
        let executor = cx.background_executor();
        let written = executor.spawn(async move { put(&part) });
        cx.spawn(async move |this, cx| {
            let result = written.await;
            let _ = this.update(cx, |this, cx| {
                // A file that is there is never replaced, so the name can be another one.
                if let Ok(Written {
                    there: Some(target),
                    ..
                }) = &result
                {
                    let name = target.file_name().unwrap_or_default().to_string_lossy();
                    cx.emit(Heard(Say::Speak(format!("Saved as {name}."))));
                }
                this.call(cx, |drive, now| match Came::of(result) {
                    Came::Part(result) => drive.wrote_part(load, result, now),
                    Came::Unnamed(why) => drive.not_named(load, why, now),
                });
            });
        })
        .detach();
    }

    /// Bytes for a view stay in memory until all of them are there.
    fn show(&mut self, view: u64, part: Part, cx: &mut Context<Self>) {
        let load = part.load;
        let bytes = self.shown.entry(load).or_default();
        bytes.extend_from_slice(&part.bytes.0);
        if part.is_last
            && let Some(bytes) = self.shown.remove(&load)
        {
            let executor = cx.background_executor();
            let drawn = executor.spawn(async move { picture::drawn(&bytes, MOST_SIDE) });
            cx.spawn(async move |this, cx| {
                let drawn = drawn.await.map_or(Picture::Failed, Picture::Here);
                let _ = this.update(cx, |this, cx| {
                    // The view can be gone by now.
                    if let Some(picture) = this.pictures.get_mut(&view) {
                        *picture = drawn;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.defer_in_self(move |this, cx| {
            this.call(cx, |drive, now| drive.wrote(load, Ok(()), now));
        });
    }

    /// A number for a view, such as for its search.
    /// Holds the recent files open for a while.
    fn keep_recent(&mut self, cx: &mut Context<Self>) {
        if self.jumps.is_none() {
            self.call(cx, |drive, now| drive.open_list(&Shelf::Recent, now));
        }
        let ends = cx.background_executor().timer(JUMP_FOR);
        let ends = cx.spawn(async move |this, cx| {
            ends.await;
            let _ = this.update(cx, |this, cx| {
                this.call(cx, |drive, now| drive.close_list(&Shelf::Recent, now));
                this.jumps = None;
            });
        });
        self.jumps = Some((self.access.now(cx).ticks, ends));
    }

    /// Somebody uses the window's own search. The page with the results takes it from here.
    pub fn look_for(&mut self, phrase: &str, cx: &mut Context<Self>) {
        self.phrase = Some(phrase.to_owned().into());
        cx.emit(Sought);
    }

    pub fn phrase(&self) -> Option<SharedString> {
        self.phrase.clone()
    }

    pub fn new_view(&mut self) -> u64 {
        self.last_view += 1;
        self.last_view
    }

    // Pictures.

    /// Loads a picture for a view, and gives it a number to ask for it.
    pub fn open_picture(&mut self, file: &Id, revision: i64, cx: &mut Context<Self>) -> u64 {
        let view = self.new_view();
        self.pictures.insert(view, Picture::Loading);
        let file = [file.clone()];
        let loaded = self.with(cx, |drive, now| {
            drive.load(&file, Some(revision), &To::View(view), now)
        });
        if !matches!(loaded, Some(Ok(_))) {
            self.pictures.insert(view, Picture::Failed);
        }
        view
    }

    /// A view whose picture or film doesn't come any more says so.
    fn miss_views(&mut self, cx: &App) {
        for load in self.drive(cx).map(Drive::loads).unwrap_or_default() {
            let (To::View(view), Some(why)) = (load.to, load.failed) else {
                continue;
            };
            if let Some(picture) = self.pictures.get_mut(&view) {
                *picture = Picture::Failed;
            }
            self.fail_play(view, why);
        }
    }

    pub fn close_picture(&mut self, view: u64, cx: &mut Context<Self>) {
        let_go(self.pictures.remove(&view), cx);
        let loads = self.drive(cx).map(Drive::loads).unwrap_or_default();
        let own = loads.into_iter().find(|load| load.to == To::View(view));
        if let Some(load) = own {
            self.shown.remove(&load.number);
            self.call(cx, |drive, now| drive.cancel(load.number, now));
        }
    }

    pub fn picture(&self, view: u64) -> Option<&Picture> {
        self.pictures.get(&view)
    }

    /// The pictures of a presentation, for a view that shows this version of it.
    pub fn album(&self, file: &Id, revision: i64, cx: &mut App) -> Entity<Album> {
        let (access, file) = (self.access.clone(), file.clone());
        cx.new(|cx| Album::new(access, file, revision, cx))
    }

    // What someone adds.

    /// Adds files and whole folders that someone chose or dropped. If others will read them and
    /// one says where it was taken, nothing leaves, and all of them come back for the question.
    pub fn add(
        &mut self,
        paths: Vec<PathBuf>,
        place: FilePlace,
        people: Vec<Person>,
        cx: &mut Context<Self>,
    ) -> Task<Option<Adding>> {
        let into = self
            .drive(cx)
            .is_none_or(|drive| others_read(&place, &people, drive.me()));
        let goal = Goal::New(place, people);
        self.bring(move || gather(&paths, into), goal, cx)
    }

    /// Uploads a new version of a file, over the one that somebody saw when they wanted that, or
    /// gives it back in the same way.
    pub fn replace(
        &mut self,
        (file, seen): (Id, i64),
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Option<Adding>> {
        let into = self.drive(cx).is_none_or(|drive| drive.others_read(&file));
        let look = move || match Chosen::look(&path, into) {
            Ok(own) => {
                let batch = Batch {
                    folder: None,
                    files: vec![own],
                };
                (vec![batch], None)
            }
            Err(why) => (vec![], Some(why)),
        };
        self.bring(look, Goal::Over(file, seen), cx)
    }

    /// Uploads a file that becomes no file of its own here.
    pub fn send_alone(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Result<Entity<Sending>, String>> {
        let executor = cx.background_executor();
        let found = executor.spawn(async move { disk::look(&path) });
        cx.spawn(async move |this, cx| {
            let picked = found.await?;
            let sending = this.update(cx, |this, cx| {
                let start = Start {
                    place: Place::Own,
                    name: picked.name,
                    mime: picked.mime,
                    size: picked.size,
                    dimensions: None,
                    blurhash: None,
                    thumbnail_size: None,
                };
                let source = picked.source;
                let read = move |variant, bytes| disk::read(&source, variant, bytes);
                this.access.upload(start, read, cx)
            });
            sending.map_err(|_| CLOSED.to_owned())
        })
    }

    fn bring(
        &mut self,
        look: impl FnOnce() -> (Vec<Batch>, Option<String>) + Send + 'static,
        goal: Goal,
        cx: &mut Context<Self>,
    ) -> Task<Option<Adding>> {
        let executor = cx.background_executor();
        let found = executor.spawn(async move { look() });
        cx.spawn(async move |this, cx| {
            let (batches, problem) = found.await;
            let asks = this.update(cx, |this, cx| {
                if let Some(problem) = problem {
                    cx.emit(Heard(Say::Tell(problem)));
                }
                this.send(Adding::new(batches, goal), cx)
            });
            asks.ok().flatten()
        })
    }

    /// Lets these files go, unless there is still something to ask.
    pub fn send(&mut self, adding: Adding, cx: &mut Context<Self>) -> Option<Adding> {
        let (goal, going) = match adding.settle() {
            Ok(settled) => settled,
            Err(adding) => return Some(adding),
        };
        for (folder, files) in going {
            match &goal {
                Goal::New(place, people) => {
                    self.with(cx, |drive, now| {
                        drive.upload(folder, files, place, people, now)
                    });
                }
                Goal::Over(file, seen) => {
                    for (source, _) in files {
                        let begun =
                            self.with(cx, |drive, now| drive.replace(file, *seen, source, now));
                        if let Some(Err(why)) = begun {
                            cx.emit(Heard(Say::Tell(why)));
                        }
                    }
                }
            }
        }
        None
    }
}

/// Calls a method of the same model after whatever runs now.
trait DeferInSelf<T> {
    fn defer_in_self(&mut self, call: impl FnOnce(&mut T, &mut Context<T>) + 'static);
}
impl<T: 'static> DeferInSelf<T> for Context<'_, T> {
    fn defer_in_self(&mut self, call: impl FnOnce(&mut T, &mut Context<T>) + 'static) {
        let this = self.weak_entity();
        self.defer(move |cx| {
            let _ = this.update(cx, call);
        });
    }
}

/// Where a download is to go. Whether that name is free, only the end says.
fn target(to: &To, name: &str) -> std::io::Result<PathBuf> {
    match to {
        To::File(target) => Ok(PathBuf::from(target)),
        To::Folder(folder) => Ok(download::within(Path::new(folder), name)),
        To::View(_) => Err(std::io::ErrorKind::InvalidInput.into()),
    }
}

/// An unfinished file for this download alone, in words that find it again after a restart.
fn reserve(to: &To, name: &str) -> std::io::Result<String> {
    download::reserve(&target(to, name)?)
}

fn got(there: &Unfinished) -> Got<'_> {
    Got {
        bytes: there.got,
        sum: &there.sum,
    }
}

/// Writes one part. With the last one the file gets its name, and this says where it is.
fn put(part: &Part) -> std::io::Result<Written> {
    let place = part
        .place
        .as_deref()
        .ok_or(std::io::ErrorKind::InvalidInput)?;
    let target = target(&part.to, &part.name)?;
    let got = Got {
        bytes: part.from,
        sum: &part.sum,
    };
    download::write(place, &target, got, &part.bytes.0, part.is_last)
}

/// What came of a part of a download.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Came {
    /// The sum of all until there, or why it couldn't be written.
    Part(Result<String, String>),
    /// All of it is there, and only its name is missing. People are told to rename it, so it has to stay.
    Unnamed(String),
}

impl Came {
    pub(crate) fn of(result: std::io::Result<Written>) -> Self {
        match result {
            Ok(written) => Self::Part(Ok(written.sum)),
            Err(error) => match download::told(&error) {
                Some(why) => Self::Unnamed(why),
                None => Self::Part(Err(NOT_WRITTEN.to_owned())),
            },
        }
    }
}

/// Where a download is offered to go.
pub fn downloads() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}
