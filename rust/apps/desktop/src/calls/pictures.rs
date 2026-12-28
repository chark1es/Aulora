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
};

/// Sizes are rounded up to this, so that a window that is being resized doesn't ask for
/// another size in every frame.
const STEP: u32 = 32;

pub struct Pictures {
    people: Entity<People>,
    here: HashMap<TileKey, Arc<RenderImage>>,
    /// Which tab draws what, and how large, in real pixels.
    wanted: HashMap<(EntityId, TileKey), (u32, u32)>,
    /// What the engine knows of that.
    told: HashMap<TileKey, (u32, u32)>,
    call: Option<CallId>,
    /// Show the own camera as a mirror does.
    pub mirror: bool,
    _follows: Task<()>,
}

/// For GPUI, which wants blue first, as the engine has it.
pub fn image(frame: &BgraFrame, mirror: bool) -> Option<Arc<RenderImage>> {
    if frame.width == 0 || frame.height == 0 {
        return None;
    }
    let mut picture = image::RgbaImage::from_raw(frame.width, frame.height, frame.data.clone())?;
    if mirror {
        image::imageops::flip_horizontal_in_place(&mut picture);
    }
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
        let changed = Arc::<Mutex<HashSet<TileKey>>>::default();
        // One is enough, however many pictures come before the window has time.
        let (wake, woken) = async_channel::bounded(1);
        let new = changed.clone();
        people.update(cx, |people, _| {
            people.calls_mut().on_picture(move |tile| {
                let mut new = new.lock().unwrap_or_else(PoisonError::into_inner);
                new.insert(tile.clone());
                let _ = wake.try_send(());
            });
        });
        cx.new(|cx: &mut Context<Self>| Self {
            people,
            here: HashMap::new(),
            wanted: HashMap::new(),
            told: HashMap::new(),
            call: None,
            mirror: true,
            _follows: cx.spawn(async move |this, cx| {
                while woken.recv().await.is_ok() {
                    let new = {
                        let mut new = changed.lock().unwrap_or_else(PoisonError::into_inner);
                        std::mem::take(&mut *new)
                    };
                    if this.update(cx, |this, cx| this.take(new, cx)).is_err() {
                        return;
                    }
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
            let mirror = self.mirror && tile == TileKey::OwnCamera;
            let old = match frame.and_then(|frame| image(&frame, mirror)) {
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
