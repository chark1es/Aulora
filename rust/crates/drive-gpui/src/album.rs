//! The pictures of an open presentation. Only those of the slide on screen are loaded, a few at a
//! time, and others stay as long as there is room. A picture that is the same in the next version
//! of the file isn't loaded again, or every small change would make it blink.

use std::collections::HashMap;

use aulora_api::{
    Id,
    documents::Image,
    files::{Action as _, GetImages, Images},
};
use aulora_api_client::sign_in::Request;
use aulora_feature::Access;
use aulora_local_files::picture;
use gpui::{AsyncApp, Context, Subscription, Task, WeakEntity};

use crate::model::{Picture, let_go};

/// So many are loaded at once.
const AT_ONCE: usize = 3;
/// An address is asked for anew after so long, before it ends by itself.
const ADDRESS_MS: u64 = 3 * 60 * 1000;
/// The server gives none that is larger, in bytes.
const LARGEST: u64 = 20 * 1024 * 1024;
/// The longest side that is kept. A slide is seldom wider on a screen.
const SIDE: u32 = 2048;
/// What all pictures here may take in memory, and what they are cut down to as soon as another
/// slide is shown.
const MOST: usize = 256 * 1024 * 1024;
const KEPT: usize = 60 * 1024 * 1024;

/// The name of its part, and the checksum of its bytes.
type Key = (String, u32);

fn key(image: &Image) -> Key {
    (image.part.clone(), image.sum)
}

fn weight(picture: &Picture) -> usize {
    let Picture::Here(picture) = picture else {
        return 0;
    };
    let size = picture.size(0);
    let side = |own: i32| usize::try_from(own).unwrap_or(0);
    side(size.width.0) * side(size.height.0) * 4
}

pub struct Album {
    access: Access,
    file: Id,
    revision: i64,
    /// Where they are, and when that was said.
    address: Option<(Images, u64)>,
    asks: Option<Task<()>>,
    here: HashMap<Key, Picture>,
    loads: HashMap<Key, Task<()>>,
    /// Those of the slide on screen, and which of them nobody has begun to load.
    shown: Vec<Key>,
    waits: Vec<Key>,
    _ends: Subscription,
}

impl Album {
    pub fn new(access: Access, file: Id, revision: i64, cx: &mut Context<Self>) -> Self {
        let ends = cx.on_release(|this, cx| {
            let_go(this.here.drain().map(|(_, picture)| picture), cx);
        });
        Self {
            access,
            file,
            revision,
            address: None,
            asks: None,
            here: HashMap::new(),
            loads: HashMap::new(),
            shown: vec![],
            waits: vec![],
            _ends: ends,
        }
    }

    /// Nothing if nobody has asked for it.
    pub fn picture(&self, image: &Image) -> Option<&Picture> {
        self.here.get(&key(image))
    }

    /// These are on screen now, in this version of the file.
    pub fn look(&mut self, revision: i64, images: &[Image], cx: &mut Context<Self>) {
        let mut shown: Vec<Key> = images.iter().map(key).collect();
        shown.sort();
        shown.dedup();
        if self.revision == revision && self.shown == shown {
            return;
        }
        if self.revision != revision {
            (self.revision, self.address, self.asks) = (revision, None, None);
        }
        self.shown = shown;
        let shown = &self.shown;
        self.loads.retain(|key, _| shown.contains(key));
        // What couldn't be loaded gets another chance, and so does what nobody loads any more.
        let loads = &self.loads;
        self.here.retain(|key, picture| match picture {
            Picture::Here(_) => true,
            Picture::Loading => loads.contains_key(key),
            Picture::Failed => false,
        });
        self.make_room(cx);
        let is_missing =
            |key: &&Key| !self.here.contains_key(*key) && !self.loads.contains_key(*key);
        self.waits = self.shown.iter().filter(is_missing).cloned().collect();
        self.go_on(cx);
    }

    /// Lets go of pictures of other slides until the rest is small enough.
    fn make_room(&mut self, cx: &mut Context<Self>) {
        let mut all: usize = self.here.values().map(weight).sum();
        let others = self.here.keys().filter(|key| !self.shown.contains(key));
        let others: Vec<Key> = others.cloned().collect();
        for key in others {
            if all <= KEPT {
                return;
            }
            let gone = self.here.remove(&key);
            all -= gone.as_ref().map_or(0, weight);
            let_go(gone, cx);
        }
    }

    fn go_on(&mut self, cx: &mut Context<Self>) {
        if self.waits.is_empty() {
            return;
        }
        let now = self.access.now(cx).ticks;
        let address = self.address.as_ref();
        let address = address.filter(|(_, since)| now.saturating_sub(*since) < ADDRESS_MS);
        let Some((images, _)) = address.cloned() else {
            return self.ask(cx);
        };
        while self.loads.len() < AT_ONCE
            && let Some(key) = self.waits.pop()
        {
            let bytes = self
                .access
                .fetch(&images.of(&key.0), Some(0..LARGEST + 1), cx);
            let executor = cx.background_executor().clone();
            let own = key.clone();
            let load = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let drawn = match bytes.await {
                    // The end is missing if so many came.
                    Ok(bytes) if bytes.0.len() as u64 <= LARGEST => {
                        let draws = async move { picture::drawn(&bytes.0, SIDE) };
                        executor.spawn(draws).await
                    }
                    _ => None,
                };
                let picture = drawn.map_or(Picture::Failed, Picture::Here);
                let _ = this.update(cx, |this, cx| this.loaded(own, picture, cx));
            });
            self.here.insert(key.clone(), Picture::Loading);
            self.loads.insert(key, load);
        }
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.asks.is_some() {
            return;
        }
        let question = GetImages {
            file: self.file.clone(),
            revision: self.revision,
        };
        let answer = self
            .access
            .call(Request::post(GetImages::PATH, &question), cx);
        self.asks = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let answer = answer.await.ok();
                let answer = answer.and_then(|answer| serde_json::from_str(&answer).ok());
                let _ = this.update(cx, |this, cx| {
                    this.asks = None;
                    this.address = answer.map(|images| (images, this.access.now(cx).ticks));
                    if this.address.is_some() {
                        return this.go_on(cx);
                    }
                    for key in std::mem::take(&mut this.waits) {
                        this.here.insert(key, Picture::Failed);
                    }
                    cx.notify();
                });
            }),
        );
    }

    fn loaded(&mut self, key: Key, picture: Picture, cx: &mut Context<Self>) {
        self.loads.remove(&key);
        let all: usize = self.here.values().map(weight).sum();
        let picture = if all + weight(&picture) > MOST {
            let_go([picture], cx);
            Picture::Failed
        } else {
            picture
        };
        self.here.insert(key, picture);
        self.go_on(cx);
        cx.notify();
    }
}
