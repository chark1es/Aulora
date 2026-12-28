//! Pictures of people: the uploaded one, or the one that every app draws from the account's ID.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};

use aulora_api::{
    Code, Id,
    attachments::{Attachment, Get},
};
use aulora_client_avatars::{person, svg};
use aulora_local_files::picture::{drawn, is_picture};
use aulora_people::Picture;
use aulora_ui_gpui::{kit, profile::Drawing};
use gpui::{
    AnyElement, App, Context, EntityId, Image, ImageFormat, ObjectFit, RenderImage, Task, img,
    prelude::*,
};

use crate::model::Model;

/// So many load at a time.
const LOADS: usize = 4;
/// So many stay. The largest one is as large as `SIDE` allows.
const MOST: usize = 200;
/// How often one is asked for again that didn't come, such as from a busy server, and how long
/// after the first try. Each pause is twice as long.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(2);
/// The longest side, for the largest face on a sharp screen.
const SIDE: u32 = 192;
/// The server makes no small picture of a face, so a large file isn't loaded at all.
const HEAVY: u64 = 4 * 1024 * 1024;

enum Face {
    Loading {
        _task: Task<()>,
    },
    Here(Arc<RenderImage>),
    /// It is gone, too large, or nothing that can be drawn.
    Failed,
}

#[derive(Default)]
pub(crate) struct Faces {
    all: HashMap<Id, (u64, Face)>,
    /// Counts, so that the oldest one goes first.
    turn: u64,
    /// Drawn from a text that never changes.
    made: RefCell<BTreeMap<String, Arc<Image>>>,
    /// The window's frame shows the logo.
    shows_logo: bool,
}

impl Faces {
    pub fn clear(&mut self, cx: &mut App) {
        for (_, (_, face)) in self.all.drain() {
            if let Face::Here(picture) = face {
                cx.drop_image(picture, None);
            }
        }
        self.made.borrow_mut().clear();
    }

    fn put(&mut self, file: Id, face: Face) {
        self.turn += 1;
        self.all.insert(file, (self.turn, face));
    }

    fn loading(&self) -> usize {
        let all = self.all.values();
        all.filter(|(_, face)| matches!(face, Face::Loading { .. }))
            .count()
    }

    #[cfg(test)]
    pub fn here(&self) -> usize {
        let all = self.all.values();
        all.filter(|(_, face)| matches!(face, Face::Here(_)))
            .count()
    }

    fn made(&self, seed: &str) -> Arc<Image> {
        let mut made = self.made.borrow_mut();
        if let Some(image) = made.get(seed) {
            return image.clone();
        }
        if made.len() >= 4 * MOST {
            // They cost next to nothing to make again.
            made.clear();
        }
        let image = Image::from_bytes(ImageFormat::Svg, svg(seed).into_bytes());
        let image = Arc::new(image);
        made.insert(seed.to_owned(), image.clone());
        image
    }
}

impl Model {
    /// What stands for someone. The generated picture is there until the uploaded one is.
    pub fn drawing(&self, user: &Id) -> Drawing {
        let picture = self
            .people()
            .map_or_else(|| Picture::drawn(user), |people| people.picture(user));
        let seed = match picture {
            Picture::Uploaded(file) => match self.faces.all.get(&file) {
                Some((_, Face::Here(picture))) => return Drawing::Loaded(picture.clone()),
                _ => person(user.as_str()),
            },
            Picture::Drawn(seed) => seed,
        };
        Drawing::Made(self.faces.made(&seed))
    }

    /// The same, `units` wide and high. Their name has to be beside it, because screen readers
    /// pass over this.
    pub fn face(&self, user: &Id, units: u16) -> AnyElement {
        let picture = img(self.drawing(user))
            .flex_none()
            .size(kit::space(units))
            .rounded_full()
            .object_fit(ObjectFit::Cover);
        picture.into_any_element()
    }

    /// The logo of the workspace, or the picture that its seed makes. Nothing until the
    /// workspace is known.
    pub fn logo(&self, cx: &App) -> Option<Drawing> {
        let about = self.access.workspace(cx)?.lists.workspace()?;
        let logo = about.logo.as_ref();
        let logo = logo.and_then(|logo| self.faces.all.get(logo));
        if let Some((_, Face::Here(picture))) = logo {
            return Some(Drawing::Loaded(picture.clone()));
        }
        Some(Drawing::Made(self.faces.made(&about.icon_seed)))
    }

    /// Whose picture and which logo the window's frame needs, from now on.
    pub fn frame(&mut self, view: EntityId, me: Id, cx: &mut Context<Self>) {
        self.faces.shows_logo = true;
        self.look(view, vec![me], cx);
        self.load_faces(cx);
    }

    /// The files of everything that is shown somewhere.
    fn wanted(&self, cx: &App) -> Vec<Id> {
        let people = self.people();
        let faces = self.seen().into_iter();
        let faces = faces.filter_map(|user| match people?.picture(&user) {
            Picture::Uploaded(file) => Some(file),
            Picture::Drawn(_) => None,
        });
        let about = self
            .access
            .workspace(cx)
            .and_then(|it| it.lists.workspace());
        let logo = about.and_then(|about| about.logo.clone());
        let logo = logo.filter(|_| self.faces.shows_logo);
        logo.into_iter().chain(faces).collect()
    }

    /// Loads the pictures of everybody who is shown somewhere.
    pub(crate) fn load_faces(&mut self, cx: &mut Context<Self>) {
        let room = LOADS.saturating_sub(self.faces.loading());
        if room == 0 || self.people().is_none() {
            return;
        }
        let mut wanted = self.wanted(cx);
        wanted.retain(|file| !self.faces.all.contains_key(file));
        wanted.truncate(room);
        for file in wanted {
            let task = self.load_face(file.clone(), cx);
            self.faces.put(file, Face::Loading { _task: task });
        }
    }

    fn load_face(&self, file: Id, cx: &mut Context<Self>) -> Task<()> {
        let question = Get {
            ids: vec![file.clone()],
        };
        let access = self.access.clone();
        let mut about = access.ask(&question, cx);
        cx.spawn(async move |this, cx| {
            let mut tries = 0;
            let bytes = loop {
                let found = about.await.ok().and_then(|found| found.into_iter().next());
                let Some((url, range)) = found.as_ref().and_then(address) else {
                    break None;
                };
                let bytes = cx.update(|cx| access.fetch(url, range, cx)).await;
                match bytes {
                    Err(failure) if failure.code == Code::Unavailable && tries < TRIES => {
                        let pause = PAUSE * 2_u32.pow(tries);
                        cx.background_executor().timer(pause).await;
                        tries += 1;
                        // Its address can have ended meanwhile.
                        about = cx.update(|cx| access.ask(&question, cx));
                    }
                    bytes => break bytes.ok(),
                }
            };
            let picture = match bytes {
                Some(bytes) => {
                    let work = async move { drawn(&bytes.0, SIDE) };
                    cx.background_executor().spawn(work).await
                }
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.faces
                    .put(file, picture.map_or(Face::Failed, Face::Here));
                this.drop_old(cx);
                this.load_faces(cx);
                cx.notify();
            });
        })
    }

    /// Takes the oldest pictures away that nobody sees.
    fn drop_old(&mut self, cx: &mut Context<Self>) {
        let Some(over) = self.faces.all.len().checked_sub(MOST + 1) else {
            return;
        };
        let seen = self.wanted(cx);
        let mut old: Vec<(u64, Id)> = self
            .faces
            .all
            .iter()
            .filter(|(file, (_, face))| {
                !matches!(face, Face::Loading { .. }) && !seen.contains(file)
            })
            .map(|(file, (turn, _))| (*turn, file.clone()))
            .collect();
        old.sort();
        for (_, file) in old.into_iter().take(over + 1) {
            if let Some((_, Face::Here(picture))) = self.faces.all.remove(&file) {
                cx.drop_image(picture, None);
            }
        }
    }
}

/// Where the picture is, and which part of it to ask for. Nothing if it isn't one to draw.
fn address(about: &Attachment) -> Option<(&str, Option<std::ops::Range<u64>>)> {
    if !is_picture(about.mime.as_deref()) {
        return None;
    }
    if let Some(small) = &about.thumbnail_url {
        return Some((small, None));
    }
    (1..=HEAVY)
        .contains(&about.size)
        .then_some((about.url.as_str(), Some(0..about.size)))
}
