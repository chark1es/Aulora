//! Pictures of people: the uploaded one, or the one that every app draws from the account's ID.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use aulora_api::{
    Id,
    attachments::{Attachment, Get, MAX_IDS},
};
use aulora_client_avatars::svg;
use aulora_local_files::picture::{drawn, is_picture};
use aulora_people::Picture;
use aulora_ui_gpui::kit;
use gpui::{
    AnyElement, Context, Image, ImageFormat, ObjectFit, RenderImage, Task, div, img, prelude::*,
};

use crate::model::Model;

/// So many load at a time.
const LOADS: usize = 4;
/// So many stay. The largest one is as large as `SIDE` allows.
const MOST: usize = 200;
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
}

impl Faces {
    pub fn clear(&mut self, cx: &mut gpui::App) {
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
    /// What stands for someone, `units` wide and high. Their name has to be beside it, because
    /// screen readers pass over this.
    pub fn face(&self, user: &Id, units: u16) -> AnyElement {
        let picture = self
            .people()
            .map_or_else(|| Picture::drawn(user), |people| people.picture(user));
        let round = div()
            .flex_none()
            .size(kit::space(units))
            .rounded_full()
            .overflow_hidden();
        let seed = match picture {
            Picture::Uploaded(file) => match self.faces.all.get(&file) {
                Some((_, Face::Here(picture))) => {
                    let picture = img(picture.clone())
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover);
                    return round.child(picture).into_any_element();
                }
                _ => match Picture::drawn(user) {
                    Picture::Drawn(seed) => seed,
                    Picture::Uploaded(_) => return round.into_any_element(),
                },
            },
            Picture::Drawn(seed) => seed,
        };
        let picture = img(self.faces.made(&seed)).size_full();
        round.child(picture).into_any_element()
    }

    /// Loads the pictures of everybody who is shown somewhere.
    pub(crate) fn load_faces(&mut self, cx: &mut Context<Self>) {
        let room = LOADS.saturating_sub(self.faces.loading());
        let Some(people) = self.people().filter(|_| room > 0) else {
            return;
        };
        let wanted = self.seen().into_iter().filter_map(|user| {
            let Picture::Uploaded(file) = people.picture(&user) else {
                return None;
            };
            (!self.faces.all.contains_key(&file)).then_some(file)
        });
        let wanted: Vec<Id> = wanted.take(room.min(MAX_IDS)).collect();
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
        let about = access.ask(&question, cx);
        cx.spawn(async move |this, cx| {
            let about = about.await.ok().and_then(|found| found.into_iter().next());
            let bytes = match about.as_ref().and_then(address) {
                Some((url, range)) => {
                    let bytes = cx.update(|cx| access.fetch(url, range, cx));
                    bytes.await.ok()
                }
                None => None,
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
        let people = self.people();
        let seen = self.seen().into_iter().filter_map(|user| {
            match people.map(|people| people.picture(&user)) {
                Some(Picture::Uploaded(file)) => Some(file),
                _ => None,
            }
        });
        let seen: Vec<Id> = seen.collect();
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
