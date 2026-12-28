//! Who stands where on the stage. People keep the order in which they came, and
//! whoever speaks is marked where they are: a stage that sorts itself moves away
//! from whoever wants to click on it. While somebody moves the pointer over it,
//! nothing moves at all.
use aulora_api::{Id, calls::Call};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Somebody, with their camera if it is on.
    Person,
    /// The screen that somebody shares.
    Share,
}

/// One picture on the stage, by the identity of its owner.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tile {
    pub identity: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub tile: Tile,
    /// Its owner isn't there any more, and the place is only kept so that the
    /// others stay where they are.
    pub is_left: bool,
}

/// The mouse, as a browser tells of it. It holds the stage once somebody moves it there, and
/// not if the stage was drawn under it while it lay still: whoever left it there would see
/// no screen that is shared. Browsers say in both cases that it came over the stage, and
/// Safari also tells of moves that nobody made, at the same place.
///
/// Each of these returns what [`Stage::hold`] has to hear, if there is anything new.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    at: Option<(i32, i32)>,
    is_over: bool,
    holds: bool,
}

impl Pointer {
    pub fn enters(&mut self) -> Option<bool> {
        self.is_over = true;
        None
    }

    pub fn leaves(&mut self) -> Option<bool> {
        self.is_over = false;
        core::mem::take(&mut self.holds).then_some(false)
    }

    /// It is at this place of the window. Tell it also of moves beside the stage.
    pub fn moves(&mut self, to: (i32, i32)) -> Option<bool> {
        let old = self.at.replace(to);
        let is_moved = old.is_some_and(|old| old != to);
        if self.holds || !self.is_over || !is_moved {
            return None;
        }
        self.holds = true;
        Some(true)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stage {
    places: Vec<Place>,
    /// What there is, also if it has no place yet.
    present: Vec<Tile>,
    front: Option<Tile>,
    /// What this person put in front.
    pinned: Option<Tile>,
    held: bool,
}

impl Stage {
    /// Takes the newest state of the call.
    pub fn look(&mut self, call: &Call, me: &Id) {
        // One's own screen in front of oneself would show itself for ever.
        let sharer = call.sharer.as_ref().filter(|user| *user != me);
        let shares = call
            .participants
            .iter()
            .filter(|row| Some(&row.user) == sharer)
            .map(|row| (&row.identity, Kind::Share));
        let people = call
            .participants
            .iter()
            .map(|row| (&row.identity, Kind::Person));
        self.present = shares
            .chain(people)
            .map(|(identity, kind)| Tile {
                identity: identity.clone(),
                kind,
            })
            .collect();
        if self.held {
            for place in &mut self.places {
                place.is_left = !self.present.contains(&place.tile);
            }
        } else {
            self.settle();
        }
    }

    /// The pointer holds the stage, or has left it. [`Pointer`] knows which.
    pub fn hold(&mut self, held: bool) {
        self.held = held;
        if !held {
            self.settle();
        }
    }

    /// Gives everyone their place, also while the pointer is over the stage.
    pub fn settle(&mut self) {
        self.places = self
            .present
            .iter()
            .map(|tile| Place {
                tile: tile.clone(),
                is_left: false,
            })
            .collect();
        if let Some(tile) = &self.pinned
            && !self.present.contains(tile)
        {
            self.pinned = None;
        }
        self.front = self.pinned.clone().or_else(|| {
            let share = self.present.iter().find(|tile| tile.kind == Kind::Share);
            share.cloned()
        });
    }

    /// Puts something in front, or back if it is there because of this. It may
    /// move things: the person has asked for it.
    pub fn pin(&mut self, tile: &Tile) {
        let back = self.pinned.as_ref() == Some(tile);
        self.pinned = (!back).then(|| tile.clone());
        self.settle();
    }

    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.places
    }

    #[must_use]
    pub fn is_left(&self, tile: &Tile) -> bool {
        self.places
            .iter()
            .any(|place| place.tile == *tile && place.is_left)
    }

    /// What is large. Without it, all are of the same size.
    #[must_use]
    pub fn front(&self) -> Option<&Tile> {
        self.front.as_ref()
    }

    #[must_use]
    pub fn is_pinned(&self, tile: &Tile) -> bool {
        self.pinned.as_ref() == Some(tile)
    }

    /// Somebody or something waits for a place until the pointer leaves. Offer
    /// [`Stage::settle`] outside of what must not move.
    #[must_use]
    pub fn has_news(&self) -> bool {
        self.present
            .iter()
            .any(|tile| !self.places.iter().any(|place| place.tile == *tile))
    }
}
