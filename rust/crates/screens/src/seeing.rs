//! The pictures of others in a call, as far as both phones do the same: where they stand, which
//! of them the engine loads and how large, and how a picture gets from the engine's threads to
//! the screen.
//!
//! Two rules come from a freeze on the desktop. Whoever gets a picture never waits for the main
//! thread: the engine holds the picture's tile meanwhile, and the main thread may be asking for
//! that tile. And however many pictures come, they leave the main thread at most one turn to do.
//! [`Turned`] keeps both.

use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use aulora_client_calls::stage::Kind;
use aulora_media::{
    engine::{Command, TileKey},
    video::{PlaneSink, Planes, Rotation},
};

use crate::{Client, calling::Shown};

/// A part of the screen, in the app's own unit, from its upper corner on the side where a line
/// begins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The least width of a picture beside another one.
const NARROW: f32 = 150.;
/// With less than that, nobody would recognise anything. Then they scroll.
const LOWEST: f32 = 112.;
/// The height of a picture for its width. What is in front is as wide as a screen.
const PERSON: f32 = 3. / 4.;
const FRONT: f32 = 9. / 16.;
/// The engine is only told another size in steps, so that turning the phone doesn't load
/// everything anew for a few pixels.
const STEP: u32 = 32;

/// Where each picture stands in a column of this width, and how high all of them are together.
/// What is in front goes over the whole width, and the others stand below it in their order.
/// None is higher than `tallest`, which is as much as someone sees at once: on a phone that is
/// held sideways, a shared screen would otherwise never be there in full.
pub fn lay_out(stage: &[Shown], width: f32, tallest: f32, gap: f32) -> (Vec<Area>, f32) {
    let tallest = tallest.max(LOWEST);
    let small = stage.iter().filter(|one| !one.is_front).count();
    let fits = ((width + gap) / (NARROW + gap)).floor().max(1.) as usize;
    // One alone gets everything, and nobody stands beside an empty place.
    let columns = fits.min(small.max(1)).min(4);
    let each = (width - gap * (columns - 1) as f32) / columns as f32;
    let front = stage.iter().any(|one| one.is_front);
    let (large, height) = ((width * FRONT).min(tallest), (each * PERSON).min(tallest));
    let top = if front { large + gap } else { 0. };
    let mut at = 0;
    let areas = stage.iter().map(|one| {
        if one.is_front {
            return Area {
                width,
                height: large,
                ..Area::default()
            };
        }
        let (row, column) = (at / columns, at % columns);
        at += 1;
        Area {
            x: column as f32 * (each + gap),
            y: top + row as f32 * (height + gap),
            width: each,
            height,
        }
    });
    let areas: Vec<Area> = areas.collect();
    let ends = areas.iter().map(|area| area.y + area.height);
    let height = ends.fold(0., f32::max);
    (areas, height)
}

/// The one picture for a small window over other apps: what is in front, or a screen that someone
/// shares, or else the first one who films. Nobody needs a window with themselves.
pub fn main(stage: &[Shown]) -> Option<&Shown> {
    let others = || {
        let all = stage.iter().filter(|one| one.picture.is_some());
        all.filter(|one| one.picture != Some(TileKey::OwnCamera))
    };
    let front = others().find(|one| one.is_front);
    let front = front.or_else(|| others().find(|one| one.is_whole()));
    front.or_else(|| others().next())
}

impl Shown {
    /// Whether all of it has to be seen. A face may lose its edges, but not a screen.
    pub fn is_whole(&self) -> bool {
        self.tile.kind == Kind::Share
    }

    /// What a screen reader says for its picture, and what a tap does.
    pub fn spoken(&self) -> (String, &'static str) {
        let words = match self.tile.kind {
            Kind::Share => self.name.clone(),
            Kind::Person => format!("{}, camera", self.name),
        };
        let tap = if self.is_pinned {
            "Puts it back"
        } else {
            "Puts it in front"
        };
        (words, tap)
    }
}

/// How a picture has to stand on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pose {
    /// In pixels, before it is turned.
    pub size: (u32, u32),
    pub rotation: Rotation,
    pub mirror: bool,
}

impl Pose {
    pub fn of(planes: &Planes<'_>) -> Self {
        Self {
            size: (planes.width, planes.height),
            rotation: planes.rotation,
            mirror: planes.mirror,
        }
    }

    /// Turns a picture upright, as the first four numbers of an affine transform, where a point
    /// becomes `(a * x + c * y, b * x + d * y)` and `y` grows downwards. It turns clockwise
    /// first, and then swaps left and right for a mirror.
    pub fn matrix(self) -> [f64; 4] {
        let [a, b, c, d] = match self.rotation {
            Rotation::None => [1., 0., 0., 1.],
            Rotation::Quarter => [0., 1., -1., 0.],
            Rotation::Half => [-1., 0., 0., -1.],
            Rotation::ThreeQuarters => [0., -1., 1., 0.],
        };
        if self.mirror {
            [-a, b, -c, d]
        } else {
            [a, b, c, d]
        }
    }
}

/// Tells the main thread how the picture of one tile stands, which changes when somebody turns
/// their phone. The pictures themselves don't go through that thread.
pub struct Turned {
    pose: Mutex<Option<Pose>>,
    /// The main thread was asked for a turn, and hasn't had it yet.
    waits: AtomicBool,
    /// Has to return at once, and leads to [`Turned::take`] in the main thread.
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Turned {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            pose: Mutex::default(),
            waits: AtomicBool::new(false),
            wake: Box::new(wake),
        }
    }

    /// A picture came, on a thread of the engine.
    pub fn came(&self, pose: Pose) {
        // Nobody keeps this for longer than it takes to copy it.
        let mut own = self.pose.lock().unwrap_or_else(PoisonError::into_inner);
        if own.replace(pose) == Some(pose) {
            return;
        }
        drop(own);
        if !self.waits.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
    }

    /// How the newest picture stands. Nothing before the first one.
    pub fn take(&self) -> Option<Pose> {
        // First, so that whatever comes from now on asks for another turn.
        self.waits.store(false, Ordering::Release);
        *self.pose.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the engine has to hear.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    Begins(TileKey, (u32, u32)),
    Grows(TileKey, (u32, u32)),
    Ends(TileKey),
}

/// What it has heard so far.
#[derive(Default)]
pub(crate) struct Seen {
    /// The call, and who this person is in it, which is new each time they come in. The engine
    /// has tiles of its own for that, and forgets them when somebody leaves.
    seat: Option<(String, Option<String>)>,
    told: Vec<(TileKey, (u32, u32))>,
}

impl Seen {
    fn follow(
        &mut self,
        seat: Option<(String, Option<String>)>,
        wanted: &[(TileKey, (u32, u32))],
    ) -> Vec<Change> {
        if self.seat != seat {
            self.told.clear();
            self.seat = seat;
        }
        let step = |size: u32| size.max(1).next_multiple_of(STEP);
        let wanted = wanted.iter().filter(|_| self.seat.is_some());
        let wanted = wanted.map(|(tile, (width, height))| {
            // The same picture never stands there twice.
            (tile.clone(), (step(*width), step(*height)))
        });
        let wanted: Vec<_> = wanted.collect();
        let gone = self.told.iter();
        let gone = gone.filter(|(tile, _)| !wanted.iter().any(|(own, _)| own == tile));
        let gone = gone.map(|(tile, _)| Change::Ends(tile.clone()));
        let mut out: Vec<Change> = gone.collect();
        for (tile, size) in &wanted {
            match self.told.iter().find(|(own, _)| own == tile) {
                None => out.push(Change::Begins(tile.clone(), *size)),
                Some((_, old)) if old != size => out.push(Change::Grows(tile.clone(), *size)),
                Some(_) => {}
            }
        }
        self.told = wanted;
        out
    }
}

impl Client {
    /// Which pictures are on the screen now, each with its size there in pixels. Call it
    /// whenever that may have changed, and with none of them once nobody sees the call's
    /// screen. Behind another app nothing is loaded, whatever this says, and [`Client::shown`]
    /// ends what there was. So call it again when the app is back.
    ///
    /// `sink` makes what draws a picture that wasn't there before. A tile keeps its first one for
    /// as long as it is wanted, also if the app makes new views meanwhile. See [`Turned`] for
    /// what a sink may do.
    pub fn see(
        &mut self,
        wanted: &[(TileKey, (u32, u32))],
        mut sink: impl FnMut(&TileKey) -> PlaneSink,
    ) {
        let calls = self.calling.calls.as_ref();
        let view = calls.and_then(|calls| calls.view());
        let account = view.as_ref().map(|(account, _)| *account);
        let seat = view.and_then(|(_, view)| {
            let own = view.participants.iter().find(|one| one.is_self);
            let own = own.map(|own| own.row.identity.0.to_string());
            Some((view.call.as_ref()?.id.0.to_string(), own))
        });
        // Behind another app only the small window is left, with its one picture.
        let small = self.small().filter(|_| !self.is_shown);
        let left = wanted
            .iter()
            .filter(|(tile, _)| small.as_ref() == Some(tile));
        let left: Vec<_> = left.cloned().collect();
        let wanted = if self.is_shown { wanted } else { &left };
        let changes = self.calling.seen.follow(seat, wanted);
        let Some(account) = account else { return };
        for change in changes {
            let (tile, size) = match change {
                Change::Begins(tile, size) => {
                    // Before it is loaded, or the engine would turn it into colors for nobody.
                    if let Some(engine) = self.engine() {
                        engine.draw(&tile, Some(sink(&tile)));
                    }
                    (tile, Some(size))
                }
                Change::Grows(tile, size) => (tile, Some(size)),
                Change::Ends(tile) => {
                    if let Some(engine) = self.engine() {
                        engine.draw(&tile, None);
                    }
                    (tile, None)
                }
            };
            self.order(account, Command::Show(tile, size));
        }
    }
}

impl Client {
    /// Nobody sees the app any more, so nothing is loaded for them but what a small window shows.
    pub(crate) fn unsee(&mut self) {
        let small = self.small();
        let told = self.calling.seen.told.iter();
        let left = told.filter(|(tile, _)| small.as_ref() == Some(tile));
        let left: Vec<_> = left.cloned().collect();
        self.see(&left, |_| Box::new(|_: Planes<'_>| {}));
    }

    /// The picture of the small window, if there is one.
    fn small(&self) -> Option<TileKey> {
        let call = self.call();
        let call = call.filter(|_| self.calling.floats && self.may_float())?;
        main(&call.stage)?.picture.clone()
    }

    /// Whether the workspace lets apps show pictures of its call outside their own window. That
    /// can change during a call, because it is for emergencies. Close the small window then.
    pub fn may_float(&self) -> bool {
        let view = self.calling.calls.as_ref().and_then(|calls| calls.view());
        let account = view.and_then(|(number, _)| self.accounts.account(number));
        let about = account.and_then(|account| account.lists.workspace());
        about.is_none_or(|about| about.pip_video_enabled)
    }

    /// This app can show one picture of a call in a small window over other apps. Without this
    /// there is no button for it.
    pub fn with_small_window(&mut self) {
        self.calling.can_float = true;
    }

    /// That window is there now, or is gone. Its picture, [`main`], goes on behind other apps.
    /// Tell it before [`Client::shown`] if both happen together, or the picture is loaded anew.
    pub fn floats(&mut self, on: bool) {
        self.calling.floats = on;
        if !on && !self.is_shown {
            self.unsee();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, atomic::AtomicUsize, mpsc},
        thread,
        time::Duration,
    };

    use aulora_client_calls::stage::Tile;
    use aulora_media::{
        transport::{Source, TrackKey},
        video::{DecodedPicture, Tiles},
    };

    use super::*;

    fn shown(name: &str, kind: Kind, is_front: bool) -> Shown {
        Shown {
            tile: Tile {
                identity: name.into(),
                kind,
            },
            picture: None,
            name: name.into(),
            is_front,
            is_pinned: false,
            is_speaking: false,
        }
    }

    #[test]
    fn everyone_has_a_place_and_what_is_in_front_is_large() {
        let person = |name| shown(name, Kind::Person, false);
        let (alone, height) = lay_out(&[person("theo")], 320., 600., 8.);
        assert_eq!((alone[0].width, height), (320., 240.));
        // Two beside each other, and the third below them.
        let three = [person("theo"), person("ana"), person("noor")];
        let (places, _) = lay_out(&three, 320., 600., 8.);
        assert_eq!((places[0].width, places[1].x), (156., 164.));
        assert_eq!((places[2].x, places[2].y), (0., 125.));

        let screen = shown("Theo’s screen", Kind::Share, true);
        assert!(screen.is_whole());
        let (places, height) = lay_out(&[screen, person("theo"), person("ana")], 320., 600., 8.);
        assert_eq!((places[0].width, places[0].height), (320., 180.));
        assert_eq!((places[1].y, places[2].y), (188., 188.));
        assert_eq!(height, 188. + 156. * 0.75);
        // Neither nothing nor a screen without any width ends the app.
        assert_eq!(lay_out(&[], 320., 600., 8.), (vec![], 0.));
        assert_eq!(lay_out(&three, 0., 0., 8.).0.len(), 3);
    }

    #[test]
    fn everything_large_can_be_seen_in_full_on_a_phone_held_sideways() {
        let stage = [
            shown("Theo’s screen", Kind::Share, true),
            shown("theo", Kind::Person, false),
        ];
        let (places, height) = lay_out(&stage, 900., 400., 8.);
        assert_eq!((places[0].width, places[0].height), (900., 400.));
        assert_eq!((places[1].y, height), (408., 808.));
        let (alone, _) = lay_out(&stage[1..], 900., 400., 8.);
        assert_eq!(alone[0].height, 400.);
        // With hardly any room left, it is better to scroll.
        assert_eq!(lay_out(&stage, 900., 20., 8.).0[0].height, LOWEST);
    }

    #[test]
    fn the_engine_hears_only_what_has_changed() {
        let (own, share) = (TileKey::OwnCamera, TileKey::OwnShare);
        let mut seen = Seen::default();
        let seat = |call: &str, own: &str| Some((call.to_owned(), Some(own.to_owned())));
        let call = seat("c1", "mira-1");
        // Without a call there is nothing to load.
        assert!(seen.follow(None, &[(own.clone(), (10, 10))]).is_empty());
        let first = [(own.clone(), (300, 200))];
        let begins = [Change::Begins(own.clone(), (320, 224))];
        assert_eq!(seen.follow(call.clone(), &first), begins);
        // A few pixels more aren't worth it.
        let same = [(own.clone(), (310, 210))];
        assert!(seen.follow(call.clone(), &same).is_empty());
        let both = [(share.clone(), (64, 64)), (own.clone(), (640, 480))];
        let changes = [
            Change::Begins(share.clone(), (64, 64)),
            Change::Grows(own.clone(), (640, 480)),
        ];
        assert_eq!(seen.follow(call.clone(), &both), changes);
        let ends = [Change::Ends(share), Change::Ends(own)];
        assert_eq!(seen.follow(call.clone(), &[]), ends);
        // The next call has none of the old tiles, so everything begins again.
        assert_eq!(seen.follow(call, &first), begins);
        assert_eq!(seen.follow(seat("c2", "mira-1"), &first), begins);
        // So does the same one, for whoever left it and came back before anyone looked.
        assert_eq!(seen.follow(seat("c2", "mira-2"), &first), begins);
    }

    #[test]
    fn the_small_window_shows_what_matters_most_and_never_oneself() {
        let films = |mut one: Shown, tile: TileKey| {
            one.picture = Some(tile);
            one
        };
        let remote = |seat: &str, source| {
            TileKey::Remote(TrackKey {
                seat: seat.into(),
                source,
            })
        };
        let mira = films(shown("mira", Kind::Person, true), TileKey::OwnCamera);
        let quiet = shown("noor", Kind::Person, false);
        assert!(main(&[mira.clone(), quiet.clone()]).is_none());
        let theo = remote("theo", Source::Camera);
        let theo = films(shown("theo", Kind::Person, false), theo);
        let ana = remote("ana", Source::Camera);
        let mut ana = films(shown("ana", Kind::Person, false), ana);
        let screen = remote("ana", Source::Share);
        let screen = films(shown("Ana’s screen", Kind::Share, false), screen);
        let name = |stage: &[Shown]| main(stage).unwrap().name.clone();
        let mut all = vec![mira, quiet, theo, ana.clone()];
        assert_eq!(name(&all), "theo");
        all.push(screen);
        assert_eq!(name(&all), "Ana’s screen");
        ana.is_front = true;
        all[3] = ana;
        assert_eq!(name(&all), "ana");
    }

    fn pose(degrees: i32) -> Pose {
        Pose {
            size: (4, 2),
            rotation: Rotation::from_degrees(degrees),
            mirror: false,
        }
    }

    #[test]
    fn a_picture_is_turned_upright_and_then_mirrored() {
        // Where a point at the right edge goes.
        let right = |pose: Pose| {
            let [a, b, _, _] = pose.matrix();
            (a as i32, b as i32)
        };
        let turns = [0, 90, 180, 270].map(|degrees| right(pose(degrees)));
        // To the right, down, to the left and up: that is clockwise.
        assert_eq!(turns, [(1, 0), (0, 1), (-1, 0), (0, -1)]);
        let mirrored = |degrees| {
            right(Pose {
                mirror: true,
                ..pose(degrees)
            })
        };
        assert_eq!((mirrored(0), mirrored(90)), ((-1, 0), (0, 1)));
    }

    struct Gray;

    impl DecodedPicture for Gray {
        fn size(&self) -> (u32, u32) {
            (2, 2)
        }
        fn write_bgra(&self, _: &mut [u8]) {}
        fn planes(&self, read: &mut dyn FnMut(Planes<'_>)) -> bool {
            read(Planes {
                width: 2,
                height: 2,
                y: &[0; 4],
                u: &[0],
                v: &[0],
                strides: [2, 1, 1],
                rotation: Rotation::Quarter,
                mirror: false,
            });
            true
        }
    }

    /// The main thread asks for a tile while its picture is being drawn. If whoever draws it
    /// waited for the main thread, this test would never end, so it has a limit.
    #[test]
    fn a_picture_never_waits_for_the_main_thread() {
        let (ended, over) = mpsc::channel();
        thread::spawn(move || {
            // Turns that the main thread has to do, and does only once it is free.
            let (turn, turns) = mpsc::channel();
            let turned = Arc::new(Turned::new(move || {
                let _ = turn.send(());
            }));
            let tiles = Arc::new(Tiles::new(|_: &u8| {}));
            let (inside, is_inside) = mpsc::channel();
            let own = Arc::clone(&turned);
            let sink = move |planes: Planes<'_>| {
                let _ = inside.send(());
                // Long enough for the main thread to get as far as the tile.
                thread::sleep(Duration::from_millis(50));
                own.came(Pose::of(&planes));
            };
            tiles.set_sink(&1, Some(Box::new(sink)));
            tiles.set_visible(&1, true);
            let engine = {
                let tiles = Arc::clone(&tiles);
                thread::spawn(move || tiles.push(&1, &Gray))
            };
            is_inside.recv().unwrap();
            tiles.set_sink(&1, None);
            engine.join().unwrap();
            turns.recv().unwrap();
            assert_eq!(turned.take().unwrap().rotation, Rotation::Quarter);
            ended.send(()).unwrap();
        });
        let limit = Duration::from_secs(20);
        assert!(over.recv_timeout(limit).is_ok(), "both wait for each other");
    }

    /// On a slow phone the next picture is there before the main thread had its turn.
    #[test]
    fn however_many_come_one_turn_waits() {
        let turns = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&turns);
        let turned = Turned::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(turned.take(), None);
        for at in 0..1_000 {
            turned.came(pose(at * 90));
        }
        assert_eq!(turns.load(Ordering::Relaxed), 1);
        assert_eq!(turned.take(), Some(pose(999 * 90)));
        // One that stands like the last one is nothing new.
        turned.came(pose(999 * 90));
        assert_eq!(turns.load(Ordering::Relaxed), 1);
        turned.came(pose(0));
        assert_eq!(turns.load(Ordering::Relaxed), 2);
    }
}
