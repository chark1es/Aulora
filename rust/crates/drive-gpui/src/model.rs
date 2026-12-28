//! The files of one account, for all of its tabs and windows. `aulora-drive` decides everything.
//! This carries it out: requests through the account, the store in its thread, and the disk away
//! from the interface's thread.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use aulora_account::{Account, Accounts, Now as Clock};
use aulora_api::{
    Id,
    attachments::Variant,
    files::{FilePlace, Person},
};
use aulora_client_files::{
    making,
    viewer::{Can, Pdf},
};
use aulora_drive::{Disk, Drive, Keeper, Now, Out, Part, Runner, Say, Source, Step, To};
use aulora_feature::Access;
use aulora_local_files::{disk, download, folder, picture};
use gpui::{App, Context, Entity, EventEmitter, RenderImage, Subscription, Task};

/// This app has editors, and the server draws pages of a PDF for it.
const CAN: Can = Can {
    edit: true,
    pdf: Pdf::Server,
};
/// A picture is drawn no larger than that.
const MOST_SIDE: u32 = 4096;
/// The largest file that a view takes into memory.
pub const MOST_SHOWN: i64 = 60 * 1024 * 1024;
/// Of a picture of a page. Hardly one is larger.
const MOST_PAGE: u64 = 16 * 1024 * 1024;
const NOT_WRITTEN: &str = "This file couldn’t be saved here. Is there enough space?";
const TOO_MANY: &str = "Only the first 2,000 files of this folder were added.";
const NOTHING: &str = "There is no file in it that can be added.";

/// Something that a view may have to follow.
#[derive(Clone, Debug)]
pub struct Heard(pub Say);
impl EventEmitter<Heard> for Files {}

/// A picture for a view.
#[derive(Clone)]
pub enum Picture {
    Loading,
    Here(Arc<RenderImage>),
    Failed,
}

type Targets = Arc<Mutex<HashMap<u64, PathBuf>>>;
/// A picture of one page of a PDF.
type Page = (Id, u32, u32);

pub struct Files {
    access: Access,
    /// Nothing if nobody is signed in there any more.
    runner: Option<Runner>,
    /// It works in the store's thread.
    keeper: Arc<Mutex<Keeper>>,
    wake: Option<Task<()>>,
    /// Where on the disk each download goes, once that is known.
    targets: Targets,
    /// Bytes for views, until all of them are there, by the number of the download.
    shown: HashMap<u64, Vec<u8>>,
    /// Pictures that somebody looks at, by the number of the view.
    pictures: HashMap<u64, Picture>,
    pages: HashMap<Page, Picture>,
    /// Pages that the server refused once. The next time is the last one.
    refused: HashSet<Page>,
    last_view: u64,
    channels: Vec<Id>,
    _follows: [Subscription; 2],
}

/// Every view of an account's files shares one.
pub fn files(access: &Access, cx: &mut App) -> Entity<Files> {
    let own = access.clone();
    access.share("files", cx, move |cx| Files::new(own, cx))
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
            targets: Targets::default(),
            shown: HashMap::new(),
            pictures: HashMap::new(),
            pages: HashMap::new(),
            refused: HashSet::new(),
            last_view: 0,
            channels: vec![],
            _follows: follows,
        };
        if let Some(step) = step {
            this.follow(step, cx);
        }
        this
    }

    pub fn account<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        self.access.workspace(cx)
    }

    /// Nothing once nobody is signed in there any more. Then nothing of it may stay on screen.
    pub fn drive(&self, cx: &App) -> Option<&Drive> {
        self.account(cx)?;
        self.runner.as_ref().map(Runner::drive)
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

    /// The workspace's channels may be others now, and lists of those that are gone are erased.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.account(cx) else {
            return;
        };
        let channels: Vec<_> = account.lists.channels().cloned().collect();
        let ids: Vec<Id> = channels.iter().map(|channel| channel.id.clone()).collect();
        if ids != self.channels {
            self.channels = ids;
            self.call(cx, |drive, now| drive.channels(&channels, now));
        }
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
            let done = self.access.store(
                move |store| {
                    let mut keeper = keeper.lock().unwrap_or_else(PoisonError::into_inner);
                    keeper.run(store, job)
                },
                cx,
            );
            cx.spawn(async move |this, cx| {
                if let Some(Some(back)) = done.await {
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
            Disk::Look { load, to, name } => {
                let executor = cx.background_executor();
                let found = executor.spawn(async move { there(&to, &name) });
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
            Disk::Drop { to, name } => {
                let executor = cx.background_executor();
                let forget = async move {
                    if let Some(target) = target(&to, &name) {
                        // At worst an unfinished file stays, with a name that says so.
                        let _ = download::forget(&target);
                    }
                };
                executor.spawn(forget).detach();
            }
        }
    }

    fn write(&mut self, part: Part, cx: &mut Context<Self>) {
        let load = part.load;
        if let To::View(view) = part.to {
            return self.show(view, part, cx);
        }
        let targets = self.targets.clone();
        let executor = cx.background_executor();
        let written = executor.spawn(async move { put(&targets, &part) });
        cx.spawn(async move |this, cx| {
            let result = written.await.map_err(|_| NOT_WRITTEN.to_owned());
            let _ = this.update(cx, |this, cx| {
                // A file that is there is never replaced, so the name can be another one.
                if let Ok(Some(target)) = &result {
                    let name = target.file_name().unwrap_or_default().to_string_lossy();
                    cx.emit(Heard(Say::Speak(format!("Saved as {name}."))));
                }
                let result = result.map(drop);
                this.call(cx, |drive, now| drive.wrote(load, result, now));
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

    pub fn close_picture(&mut self, view: u64, cx: &mut Context<Self>) {
        self.pictures.remove(&view);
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

    pub fn page(&self, file: &Id, page: u32, width: u32) -> Option<&Picture> {
        self.pages.get(&(file.clone(), page, width))
    }

    /// Loads pictures of pages that come into view, and forgets those that are out of it.
    pub fn show_pages(
        &mut self,
        file: &Id,
        wanted: Vec<aulora_client_files::pages::Picture>,
        cx: &mut Context<Self>,
    ) {
        let near = |page: u32| wanted.iter().any(|it| it.page.abs_diff(page) <= 2);
        self.pages
            .retain(|(of, page, _), _| of != file || near(*page));
        for one in wanted {
            let key = (file.clone(), one.page, one.width);
            if self.pages.contains_key(&key) {
                continue;
            }
            self.pages.insert(key.clone(), Picture::Loading);
            // Without a range it could be a small picture only.
            let bytes = 0..MOST_PAGE;
            let fetched = self.access.fetch(&one.path, Some(bytes), cx);
            let executor = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                let fetched = fetched.await;
                let refused = fetched.is_err();
                let drawn = match fetched {
                    Ok(bytes) => {
                        let work = async move { picture::drawn(&bytes.0, MOST_SIDE) };
                        executor.spawn(work).await
                    }
                    Err(_) => None,
                };
                let _ = this.update(cx, |this, cx| {
                    let drawn = drawn.map_or(Picture::Failed, Picture::Here);
                    let (file, ..) = key.clone();
                    if let Some(page) = this.pages.get_mut(&key) {
                        *page = drawn;
                    }
                    if refused && this.refused.insert(key.clone()) {
                        // Mostly its address has ended. It is asked for again under a new one.
                        this.pages.remove(&key);
                        this.call(cx, |drive, now| drive.renew_pages(&file, true, now));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub fn close_pages(&mut self, file: &Id) {
        self.pages.retain(|(of, ..), _| of != file);
        self.refused.retain(|(of, ..)| of != file);
    }

    // What someone adds.

    /// Adds files and whole folders that someone chose or dropped.
    pub fn add(
        &mut self,
        paths: Vec<PathBuf>,
        place: FilePlace,
        people: Vec<Person>,
        cx: &mut Context<Self>,
    ) {
        let executor = cx.background_executor();
        let found = executor.spawn(async move { gather(&paths) });
        cx.spawn(async move |this, cx| {
            let (batches, problem) = found.await;
            let _ = this.update(cx, |this, cx| {
                for (folder, files) in batches {
                    this.with(cx, |drive, now| {
                        drive.upload(folder, files, &place, &people, now)
                    });
                }
                if let Some(problem) = problem {
                    cx.emit(Heard(Say::Tell(problem)));
                }
            });
        })
        .detach();
    }

    /// Uploads a new version of a file.
    pub fn replace(&mut self, file: Id, path: PathBuf, cx: &mut Context<Self>) {
        let executor = cx.background_executor();
        let picked = executor.spawn(async move { disk::look(&path).map(source) });
        cx.spawn(async move |this, cx| {
            let picked = picked.await;
            let _ = this.update(cx, |this, cx| {
                let result = match picked {
                    Ok(source) => {
                        let begun = this.with(cx, |drive, now| drive.replace(&file, source, now));
                        begun.unwrap_or(Ok(0)).map(drop)
                    }
                    Err(why) => Err(why),
                };
                if let Err(why) = result {
                    cx.emit(Heard(Say::Tell(why)));
                }
            });
        })
        .detach();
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

/// Where a download goes, by what the shared state knows of it.
fn target(to: &To, name: &str) -> Option<PathBuf> {
    match to {
        To::File(target) => Some(PathBuf::from(target)),
        To::Folder(folder) => Some(Path::new(folder).join(name)),
        To::View(_) => None,
    }
}

/// How much of an unfinished download is on the disk.
fn there(to: &To, name: &str) -> u64 {
    match target(to, name).map(|target| download::written(&target)) {
        Some(download::Written::Part(bytes)) => bytes,
        // A whole file with this name is somebody else's, since the last part isn't written.
        _ => 0,
    }
}

/// Writes one part. With the last one the file gets its name, and this says where it is.
fn put(targets: &Mutex<HashMap<u64, PathBuf>>, part: &Part) -> std::io::Result<Option<PathBuf>> {
    let mut targets = targets.lock().unwrap_or_else(PoisonError::into_inner);
    let known = targets.get(&part.load).cloned();
    let target = match (known, &part.to) {
        (Some(target), _) => target,
        // Another download can be going to the same name.
        (None, To::Folder(folder)) if part.from == 0 => {
            download::place(Path::new(folder), &part.name)?
        }
        (None, to) => target(to, &part.name).ok_or(std::io::ErrorKind::InvalidInput)?,
    };
    if part.is_last {
        targets.remove(&part.load);
    } else {
        targets.insert(part.load, target.clone());
    }
    // Others may write meanwhile.
    drop(targets);
    download::write(&target, part.from, &part.bytes.0, part.is_last)
}

fn source(picked: aulora_conversation::Picked) -> Source {
    Source {
        source: picked.source,
        name: picked.name,
        mime: picked.mime,
        size: picked.size,
        modified: picked.modified,
    }
}

/// The name of a folder that was added, or nothing for single files, and what is in it. Each
/// file comes with the folder that it lies in.
type Found = (Option<String>, Vec<(Source, String)>);

/// Looks at everything that someone chose, and into folders.
fn gather(paths: &[PathBuf]) -> (Vec<Found>, Option<String>) {
    let mut problem = None;
    let (mut single, mut batches) = (vec![], vec![]);
    for path in paths {
        if !path.is_dir() {
            match disk::look(path) {
                Ok(picked) => single.push((source(picked), String::new())),
                Err(why) => problem = Some(why),
            }
            continue;
        }
        let walked = folder::walk(path).unwrap_or_default();
        if walked.is_cut {
            problem = Some(TOO_MANY.into());
        } else if !walked.unread.is_empty() {
            problem = Some(format!(
                "These can’t be read: {}.",
                walked.unread.join(", ")
            ));
        }
        // What the server takes no file of isn't worth a line for each.
        let files = walked.files.into_iter();
        let files = files.map(|(picked, within)| (source(picked), within));
        let files: Vec<_> = files
            .filter(|(own, _)| making::format(&own.name, &own.mime).is_some())
            .collect();
        if files.is_empty() {
            problem = Some(NOTHING.into());
        } else {
            let name = path.file_name().map(|name| name.to_string_lossy());
            let name = name.unwrap_or_default().into_owned();
            batches.push((Some(name), files));
        }
    }
    if !single.is_empty() {
        batches.push((None, single));
    }
    (batches, problem)
}

/// Where a download is offered to go.
pub fn downloads() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(std::env::temp_dir);
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}
