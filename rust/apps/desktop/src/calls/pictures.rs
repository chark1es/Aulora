//! The moving pictures of a call, for all windows. Each is loaded once, in the largest size
//! that any tab draws it in, and only while one does.
use crate::people::People;
use aulora_media::{
    control::CallId,
    engine::{Command, TileKey},
    video::BgraFrame,
};
use gpui::{App, AppContext, Context, Entity, EntityId, RenderImage, Task};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

/// Sizes are rounded up to this, so that a window that is being resized doesn't ask for
/// another size in every frame.
const STEP: u32 = 32;

/// How long the window's thread is left alone after new pictures. A slow computer has the next
/// one before it is done with the last. Without a pause it would never do anything else.
pub(super) const PAUSE: Duration = Duration::from_millis(10);

/// The tiles with a picture that isn't here yet.
pub(super) struct News {
    tiles: Mutex<HashSet<TileKey>>,
    wake: async_channel::Sender<()>,
}

impl News {
    /// On a media thread.
    pub fn came(&self, tile: &TileKey) {
        self.tiles().insert(tile.clone());
        // One is enough, however many pictures come before the window has time.
        let _ = self.wake.try_send(());
    }

    fn tiles(&self) -> std::sync::MutexGuard<'_, HashSet<TileKey>> {
        self.tiles.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Pictures {
    people: Entity<People>,
    here: HashMap<TileKey, Arc<RenderImage>>,
    /// Which tab draws what, and how large, in real pixels.
    wanted: HashMap<(EntityId, TileKey), (u32, u32)>,
    /// What the engine knows of that.
    told: HashMap<TileKey, (u32, u32)>,
    call: Option<CallId>,
    #[cfg(test)]
    pub(super) news: Arc<News>,
    _follows: Task<()>,
}

/// For GPUI, which wants blue first, as the engine has it. The engine has also turned our own
/// camera into a mirror, if someone wants that.
pub fn image(frame: &BgraFrame) -> Option<Arc<RenderImage>> {
    if frame.width == 0 || frame.height == 0 {
        return None;
    }
    let picture = image::RgbaImage::from_raw(frame.width, frame.height, frame.data.clone())?;
    let frames = vec![image::Frame::new(picture)];
    Some(Arc::new(RenderImage::new(frames)))
}

/// Gives back the memory that windows have for pictures that nobody draws any more.
pub fn forget(gone: impl IntoIterator<Item = Arc<RenderImage>>, cx: &mut App) {
    for picture in gone {
        cx.drop_image(picture, None);
    }
}

impl Pictures {
    pub fn new(people: Entity<People>, cx: &mut App) -> Entity<Self> {
        let (wake, woken) = async_channel::bounded(1);
        let news = Arc::new(News {
            tiles: Mutex::default(),
            wake,
        });
        let new = news.clone();
        people.update(cx, |people, _| {
            people.calls_mut().on_picture(move |tile| new.came(tile));
        });
        cx.new(|cx: &mut Context<Self>| Self {
            people,
            here: HashMap::new(),
            wanted: HashMap::new(),
            told: HashMap::new(),
            call: None,
            #[cfg(test)]
            news: news.clone(),
            _follows: cx.spawn(async move |this, cx| {
                while woken.recv().await.is_ok() {
                    let new = std::mem::take(&mut *news.tiles());
                    if this.update(cx, |this, cx| this.take(new, cx)).is_err() {
                        return;
                    }
                    cx.background_executor().timer(PAUSE).await;
                }
            }),
        })
    }

    pub fn get(&self, tile: &TileKey) -> Option<Arc<RenderImage>> {
        self.here.get(tile).cloned()
    }

    fn take(&mut self, changed: HashSet<TileKey>, cx: &mut Context<Self>) {
        let engine = self.people.read(cx).calls().engine().cloned();
        let mut gone = vec![];
        for tile in changed {
            // One that was hidden meanwhile has none.
            let frame = engine.as_ref().and_then(|engine| engine.picture(&tile));
            let old = match frame.and_then(|frame| image(&frame)) {
                Some(new) => self.here.insert(tile, new),
                None => self.here.remove(&tile),
            };
            gone.extend(old);
        }
        forget(gone, cx);
        cx.notify();
    }

    /// The engine forgets what is shown when a call ends, so say it again in the next one.
    pub fn follow(&mut self, call: Option<CallId>, cx: &mut Context<Self>) {
        if self.call == call {
            return;
        }
        self.call = call;
        self.told.clear();
        let gone: Vec<_> = self.here.drain().map(|(_, picture)| picture).collect();
        forget(gone, cx);
        self.tell(cx);
        cx.notify();
    }

    /// `view` draws this in that many real pixels now.
    pub fn want(
        &mut self,
        view: EntityId,
        tile: TileKey,
        (width, height): (u32, u32),
        cx: &mut Context<Self>,
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let size = (width.next_multiple_of(STEP), height.next_multiple_of(STEP));
        if self.wanted.insert((view, tile), size) != Some(size) {
            self.tell(cx);
        }
    }

    /// `view` draws nothing but these any more.
    pub fn keep(&mut self, view: EntityId, drawn: &HashSet<TileKey>, cx: &mut Context<Self>) {
        let before = self.wanted.len();
        self.wanted
            .retain(|(own, tile), _| *own != view || drawn.contains(tile));
        if self.wanted.len() != before {
            self.tell(cx);
        }
    }

    fn tell(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.people.read(cx).calls().engine().cloned() else {
            self.told.clear();
            return;
        };
        let mut sizes = HashMap::<TileKey, (u32, u32)>::new();
        for ((_, tile), (width, height)) in &self.wanted {
            let most = sizes.entry(tile.clone()).or_default();
            *most = (most.0.max(*width), most.1.max(*height));
        }
        let hidden = self.told.keys().filter(|tile| !sizes.contains_key(*tile));
        let hidden: Vec<TileKey> = hidden.cloned().collect();
        let mut gone = vec![];
        for tile in hidden {
            self.told.remove(&tile);
            gone.extend(self.here.remove(&tile));
            engine.send(Command::Show(tile, None));
        }
        for (tile, size) in sizes {
            if self.told.insert(tile.clone(), size) != Some(size) {
                engine.send(Command::Show(tile, Some(size)));
            }
        }
        forget(gone, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_drawn_the_way_round_that_the_engine_made_it() {
        let frame = BgraFrame {
            width: 2,
            height: 1,
            data: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        let drawn = image(&frame).unwrap();
        assert_eq!(drawn.as_bytes(0), Some(&frame.data[..]));
    }
}
