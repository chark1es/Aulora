//! Files of messages between the disk, the screen and the server. `aulora-conversation`
//! decides about all of them. This only reads, writes and draws, away from the main thread.
use super::{People, Talking};
use aulora_api::{Id, attachments::Variant};
use aulora_client_files::words::clean;
use aulora_conversation::{About, Added, Part, Pressed, Read, Slot};
use aulora_local_files::{
    disk::{self, Chosen},
    picture,
};
use aulora_player::LocalCopy;
use gpui::{Context, RenderImage};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

const NOT_SAVED: &str = "This file couldn’t be saved there.";
/// A picture without a small one is loaded itself, up to this size.
const LIGHT: u64 = 8 * 1024 * 1024;
/// How large a picture is kept to draw it in a row.
const IN_A_ROW: u32 = 720;
/// The same for one in full size. Older graphics cards take no more than that.
const FULL: u32 = 8_192;
/// The largest file that is shown at all. All of it has to fit into the memory.
const HEAVY: u64 = 64 * 1024 * 1024;
pub const NO_DIALOG: &str = "The dialog for files couldn’t be opened.";

/// A picture in a message.
pub enum Picture {
    Loading,
    Here(Arc<RenderImage>),
    Failed,
}

/// How a file is being saved to this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saving {
    Going { done: u64, all: u64 },
    Done,
    Failed(String),
}

/// Where the parts of a download go.
pub(super) enum Sink {
    Picture {
        file: Id,
        bytes: Vec<u8>,
        /// In full size, and not for a row.
        large: bool,
    },
    Save {
        file: Id,
        /// Nothing while a part of it is being written.
        save: Arc<Mutex<Option<disk::Save>>>,
    },
    Play {
        file: Id,
        /// The same.
        copy: Arc<Mutex<Option<LocalCopy>>>,
    },
}

impl People {
    // Adding.

    pub fn files(&self, number: u64, channel: &Id, slot: &Slot) -> Vec<Added> {
        let talking = self.talking.get(&number);
        talking.map_or(vec![], |talking| talking.talks.added(channel, slot))
    }

    /// The files that an unsent message waits for.
    pub fn waits_for(&self, number: u64, message: &Id) -> Vec<Added> {
        let talking = self.talking.get(&number);
        talking.map_or(vec![], |talking| talking.talks.waits_for(message))
    }

    pub fn add_files(
        &mut self,
        number: u64,
        channel: &Id,
        slot: &Slot,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            let name = path.file_name().map(|name| name.to_string_lossy());
            let name = name.unwrap_or_default().into_owned();
            let mut file = None;
            self.talk(number, cx, |talks, accounts, now| {
                let (added, step) = talks.add(accounts, channel, slot, name, now);
                file = added;
                step
            });
            // The message is full, which was said.
            let Some(file) = file else { return };
            self.pick_file(number, file, path, cx);
        }
    }

    /// Someone is about to choose files, and an owner can have changed how large one may be.
    pub fn ask_largest(&mut self, number: u64, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.ask_largest(accounts, now)
        });
    }

    /// Also for one that failed, if someone chooses it again.
    pub fn pick_file(&mut self, number: u64, file: u64, path: PathBuf, cx: &mut Context<Self>) {
        let executor = cx.background_executor();
        let looks = executor.spawn(async move { disk::pick(&path) });
        cx.spawn(async move |this, cx| {
            let picked = looks.await;
            let _ = this.update(cx, |this, cx| {
                this.talk(number, cx, |talks, accounts, now| match picked {
                    Ok(Chosen { picked, asks: true }) => {
                        talks.ask_about(accounts, file, picked, now)
                    }
                    Ok(Chosen { picked, .. }) => talks.picked(accounts, file, picked, now),
                    Err(why) => talks.lost(accounts, file, why, now),
                });
            });
        })
        .detach();
    }

    pub fn remove_file(&mut self, number: u64, file: u64, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.remove(accounts, file, now)
        });
    }

    /// Someone sends a file although it may say where it was taken.
    pub fn send_anyway(&mut self, number: u64, file: u64, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.send_anyway(accounts, file, now)
        });
    }

    /// The first file in this place that somebody has to answer for.
    pub fn question(&self, number: u64, channel: &Id, slot: &Slot) -> Option<u64> {
        self.talking.get(&number)?.talks.question(channel, slot)
    }

    /// Why what someone writes isn't saved on this computer now.
    pub fn trouble(&self, number: u64) -> Option<&'static str> {
        self.talking.get(&number)?.talks.trouble()
    }

    /// Whether what is written there leaves by itself after the last answer.
    pub fn is_wanted(&self, number: u64, channel: &Id, slot: &Slot) -> bool {
        let talking = self.talking.get(&number);
        talking.is_some_and(|talking| talking.talks.is_wanted(channel, slot))
    }

    /// Someone presses Send. This says what that means now.
    pub fn press_send(
        &mut self,
        number: u64,
        channel: &Id,
        slot: &Slot,
        cx: &mut Context<Self>,
    ) -> Pressed {
        let mut pressed = Pressed::Send;
        self.talk(number, cx, |talks, accounts, now| {
            let (means, step) = talks.press_send(accounts, channel, slot, now);
            pressed = means;
            step
        });
        pressed
    }

    /// They don't want to send it any more, and the question stays.
    pub fn take_back(&mut self, number: u64, channel: &Id, slot: &Slot, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.take_back(accounts, channel, slot, now)
        });
    }

    pub fn send_file_again(&mut self, number: u64, file: u64, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.send_again(accounts, file, now)
        });
    }

    /// Reads what the uploads of an account need next.
    pub(super) fn read_files(&self, number: u64, reads: Vec<Read>, cx: &mut Context<Self>) {
        for read in reads {
            let wanted = read.clone();
            let executor = cx.background_executor();
            let reads = executor.spawn(async move {
                let Read {
                    source,
                    variant,
                    bytes,
                    ..
                } = wanted;
                disk::read(&source, variant, bytes)
            });
            cx.spawn(async move |this, cx| {
                let bytes = reads.await;
                let _ = this.update(cx, |this, cx| {
                    this.talk(number, cx, |talks, accounts, now| {
                        talks.read(accounts, &read, bytes, now)
                    });
                });
            })
            .detach();
        }
    }

    // Files of messages that are here.

    pub fn describe(&mut self, number: u64, channel: &Id, files: Vec<Id>, cx: &mut Context<Self>) {
        self.talk(number, cx, |talks, accounts, now| {
            talks.describe(accounts, channel, files, now)
        });
    }

    pub fn file(&self, number: u64, file: &Id) -> About<'_> {
        let talking = self.talking.get(&number);
        talking.map_or(About::Unknown, |talking| talking.talks.file(file))
    }

    pub fn picture(&self, number: u64, file: &Id) -> Option<&Picture> {
        self.talking.get(&number)?.pictures.get(file)
    }

    pub fn saving(&self, number: u64, file: &Id) -> Option<&Saving> {
        self.talking.get(&number)?.saving.get(file)
    }

    /// Loads the pictures among these files, for a view that has them in sight.
    pub fn show_pictures(&mut self, number: u64, files: &[Id], cx: &mut Context<Self>) {
        for file in files {
            let Some(talking) = self.talking.get_mut(&number) else {
                return;
            };
            let About::Here(about) = talking.talks.file(file) else {
                continue;
            };
            let variant = match (&about.thumbnail_url, about.size) {
                (Some(_), _) => Variant::Thumbnail,
                (None, ..=LIGHT) => Variant::Original,
                (None, _) => continue,
            };
            if !picture::is_picture(about.mime.as_deref()) || talking.pictures.contains_key(file) {
                continue;
            }
            talking.pictures.insert(file.clone(), Picture::Loading);
            let sink = Sink::Picture {
                file: file.clone(),
                bytes: vec![],
                large: false,
            };
            self.load(number, file, variant, sink, cx);
        }
    }

    pub fn large(&self, number: u64, file: &Id) -> Option<&Picture> {
        let (_, picture) = self.talking.get(&number)?.large.get(file)?;
        Some(picture)
    }

    /// A tab shows this picture in full size. Call [`Self::close_large`] when it no longer does.
    pub fn open_large(&mut self, number: u64, file: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        if let Some((tabs, _)) = talking.large.get_mut(file) {
            *tabs += 1;
            return;
        }
        let about = talking.talks.file(file);
        let fits = matches!(about, About::Here(about) if about.size <= HEAVY);
        let picture = if fits {
            Picture::Loading
        } else {
            Picture::Failed
        };
        talking.large.insert(file.clone(), (1, picture));
        if fits {
            let sink = Sink::Picture {
                file: file.clone(),
                bytes: vec![],
                large: true,
            };
            self.load(number, file, Variant::Original, sink, cx);
        }
    }

    pub fn close_large(&mut self, number: u64, file: &Id, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let Some((tabs, _)) = talking.large.get_mut(file) else {
            return;
        };
        *tabs -= 1;
        if *tabs > 0 {
            return;
        }
        let gone = talking.large.remove(file).map(|(_, picture)| picture);
        let ours = |sink: &Sink| matches!(sink, Sink::Picture { file: own, large: true, .. } if own == file);
        let loads = talking.loads.iter().filter(|(_, sink)| ours(sink));
        let loads: Vec<u64> = loads.map(|(load, _)| *load).collect();
        for load in loads {
            self.forget_load(number, load);
        }
        drop_images(gone.into_iter().collect(), cx);
    }

    pub(super) fn load(
        &mut self,
        number: u64,
        file: &Id,
        variant: Variant,
        sink: Sink,
        cx: &mut Context<Self>,
    ) {
        let mut load = 0;
        let mut early = vec![];
        self.talk(number, cx, |talks, accounts, now| {
            let (own, mut step) = talks.load(accounts, file, variant, now);
            load = own;
            // An empty file is there at once, and its sink isn't yet.
            early = std::mem::take(&mut step.parts);
            step
        });
        if let Some(talking) = self.talking.get_mut(&number) {
            talking.loads.insert(load, sink);
        }
        self.take_parts(number, early, cx);
    }

    /// Asks where a file should be, and saves it there.
    pub fn save_as(&mut self, number: u64, file: &Id, cx: &mut Context<Self>) {
        let About::Here(about) = self.file(number, file) else {
            return;
        };
        let name = clean(about.name.as_deref().unwrap_or_default());
        let chosen = cx.prompt_for_new_path(&downloads(), Some(&name));
        let file = file.clone();
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(target))) => this.save_file(number, &file, target, cx),
                Ok(Err(_)) => {
                    this.mark_saving(number, &file, Saving::Failed(NO_DIALOG.into()), cx);
                }
                // Nobody chose a place.
                Ok(Ok(None)) | Err(_) => {}
            });
        })
        .detach();
    }

    fn save_file(&mut self, number: u64, file: &Id, target: PathBuf, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let About::Here(about) = talking.talks.file(file) else {
            return;
        };
        let going = Saving::Going {
            done: 0,
            all: about.size,
        };
        talking.saving.insert(file.clone(), going);
        cx.notify();
        let executor = cx.background_executor();
        let begins = executor.spawn(async move { disk::Save::begin(target) });
        let file = file.clone();
        cx.spawn(async move |this, cx| {
            let begun = begins.await;
            let _ = this.update(cx, |this, cx| match begun {
                Ok(save) => {
                    let save = Arc::new(Mutex::new(Some(save)));
                    let sink = Sink::Save {
                        file: file.clone(),
                        save,
                    };
                    this.load(number, &file, Variant::Original, sink, cx);
                }
                Err(_) => this.mark_saving(number, &file, Saving::Failed(NOT_SAVED.into()), cx),
            });
        })
        .detach();
    }

    fn mark_saving(&mut self, number: u64, file: &Id, how: Saving, cx: &mut Context<Self>) {
        if let Some(talking) = self.talking.get_mut(&number) {
            talking.saving.insert(file.clone(), how);
            cx.notify();
        }
    }

    /// Takes parts of files that have arrived for an account.
    pub(super) fn take_parts(&mut self, number: u64, parts: Vec<Part>, cx: &mut Context<Self>) {
        for part in parts {
            let Some(talking) = self.talking.get_mut(&number) else {
                return;
            };
            match talking.loads.get_mut(&part.load) {
                Some(Sink::Picture { .. }) => self.take_picture(number, part, cx),
                Some(Sink::Save { file, save }) => {
                    let (file, save) = (file.clone(), save.clone());
                    self.write_part(number, file, save, part, cx);
                }
                Some(Sink::Play { file, copy }) => {
                    let (file, copy) = (file.clone(), copy.clone());
                    self.copy_part(number, file, copy, part, cx);
                }
                None => {}
            }
        }
    }

    fn take_picture(&mut self, number: u64, part: Part, cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let sink = talking.loads.get_mut(&part.load);
        let Some(Sink::Picture { file, bytes, large }) = sink else {
            return;
        };
        let (file, large) = (file.clone(), *large);
        let failed = part.bytes.is_err();
        if let Ok(more) = &part.bytes {
            bytes.extend_from_slice(&more.0);
        }
        if !part.is_last {
            return self.talk(number, cx, |talks, accounts, now| {
                talks.wrote(accounts, part.load, now)
            });
        }
        let bytes = std::mem::take(bytes);
        talking.loads.remove(&part.load);
        if failed {
            if let Some(place) = talking.place(&file, large) {
                *place = Picture::Failed;
            }
            return cx.notify();
        }
        let most = if large { FULL } else { IN_A_ROW };
        let executor = cx.background_executor();
        let draws = executor.spawn(async move { picture::drawn(&bytes, most) });
        cx.spawn(async move |this, cx| {
            let drawn = draws.await.map_or(Picture::Failed, Picture::Here);
            let _ = this.update(cx, |this, cx| {
                // Nobody looks any more if it isn't in there.
                if let Some(talking) = this.talking.get_mut(&number)
                    && let Some(place) = talking.place(&file, large)
                {
                    *place = drawn;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn write_part(
        &mut self,
        number: u64,
        file: Id,
        save: Arc<Mutex<Option<disk::Save>>>,
        part: Part,
        cx: &mut Context<Self>,
    ) {
        let Part {
            load,
            from,
            bytes,
            is_last,
        } = part;
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(why) => {
                self.forget_load(number, load);
                return self.mark_saving(number, &file, Saving::Failed(why), cx);
            }
        };
        let done = from + bytes.0.len() as u64;
        let executor = cx.background_executor();
        let writes = executor.spawn(async move {
            let mut place = save.lock().unwrap_or_else(PoisonError::into_inner);
            let mut save = place.take()?;
            save.write(&bytes.0).ok()?;
            if is_last {
                save.finish().ok()?;
            } else {
                *place = Some(save);
            }
            Some(())
        });
        cx.spawn(async move |this, cx| {
            let written = writes.await.is_some();
            let _ = this.update(cx, |this, cx| {
                if written && !is_last {
                    this.progressed(number, &file, done, cx);
                    return this.talk(number, cx, |talks, accounts, now| {
                        talks.wrote(accounts, load, now)
                    });
                }
                this.forget_load(number, load);
                let how = if written {
                    Saving::Done
                } else {
                    Saving::Failed(NOT_SAVED.into())
                };
                this.mark_saving(number, &file, how, cx);
            });
        })
        .detach();
    }

    fn progressed(&mut self, number: u64, file: &Id, now: u64, cx: &mut Context<Self>) {
        let talking = self.talking.get_mut(&number);
        if let Some(Saving::Going { done, .. }) = talking.and_then(|it| it.saving.get_mut(file)) {
            *done = now;
            cx.notify();
        }
    }

    pub(super) fn forget_load(&mut self, number: u64, load: u64) {
        if let Some(talking) = self.talking.get_mut(&number) {
            talking.talks.stop(load);
            talking.loads.remove(&load);
        }
    }

    /// Pictures take much memory, so those of a conversation go with its last view.
    pub(super) fn forget_pictures(&mut self, number: u64, files: &[Id], cx: &mut Context<Self>) {
        let Some(talking) = self.talking.get_mut(&number) else {
            return;
        };
        let gone: Vec<_> = files
            .iter()
            .filter_map(|file| talking.pictures.remove(file))
            .collect();
        drop_images(gone, cx);
    }
}

/// Takes pictures from the graphics card too, where every window has its own.
fn drop_images(gone: Vec<Picture>, cx: &mut Context<People>) {
    // A window can be drawing them right now.
    cx.defer(move |cx| {
        for picture in gone {
            if let Picture::Here(picture) = picture {
                cx.drop_image(picture, None);
            }
        }
    });
}

/// The folder that a dialog for saving opens in.
fn downloads() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let home = PathBuf::from(home.unwrap_or_default());
    let downloads = home.join("Downloads");
    if Path::is_dir(&downloads) {
        downloads
    } else {
        home
    }
}

impl Talking {
    /// Where a picture is shown, if anyone still looks at it.
    fn place(&mut self, file: &Id, large: bool) -> Option<&mut Picture> {
        if large {
            self.large.get_mut(file).map(|(_, picture)| picture)
        } else {
            self.pictures.get_mut(file)
        }
    }

    /// The files of every message that a conversation shows now.
    pub(super) fn shown_files(&self, channel: &Id) -> Vec<Id> {
        let Some(talk) = self.talks.get(channel) else {
            return vec![];
        };
        let lines = std::iter::once(talk.messages());
        let files = lines.flat_map(|line| (0..line.len()).filter_map(move |at| line.row(at)));
        files
            .flat_map(|row| row.message.attachments.iter().cloned())
            .collect()
    }
}
