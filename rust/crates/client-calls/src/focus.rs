//! Whom a small window shows, which has room for one: a shared screen, or else whoever
//! spoke last. It never shows its own viewer.
use crate::stage::{Kind, Tile};
use aulora_api::{Id, calls::Call};

#[derive(Clone, Debug, Default)]
pub struct Focus(Option<Tile>);

impl Focus {
    /// Takes the newest state. `speaks` answers for an identity.
    pub fn look(
        &mut self,
        call: Option<&Call>,
        me: &Id,
        speaks: impl Fn(&str) -> bool,
    ) -> Option<&Tile> {
        let others = || {
            let rows = call.into_iter().flat_map(|call| &call.participants);
            rows.filter(|row| row.user != *me)
        };
        let sharer = call.and_then(|call| call.sharer.as_ref());
        let share = others().find(|row| Some(&row.user) == sharer);
        let before = self.0.take().filter(|tile| tile.kind == Kind::Person);
        let stays =
            others().find(|row| before.as_ref().is_some_and(|t| t.identity == row.identity));
        // Two who speak at once don't take the place from each other.
        let person = stays
            .filter(|row| speaks(&row.identity))
            .or_else(|| others().find(|row| speaks(&row.identity)))
            .or(stays)
            .or_else(|| others().find(|row| row.media.camera))
            .or_else(|| others().next());
        let kind = if share.is_some() {
            Kind::Share
        } else {
            Kind::Person
        };
        self.0 = share.or(person).map(|row| Tile {
            identity: row.identity.clone(),
            kind,
        });
        self.0.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{call, id, row};

    fn with(people: &[&str]) -> Call {
        Call {
            participants: people.iter().map(|user| row(user, 1)).collect(),
            ..call(1)
        }
    }

    fn who(focus: &mut Focus, call: &Call, speaking: &[&str]) -> Option<(String, Kind)> {
        let tile = focus.look(Some(call), &id("me"), |who| speaking.contains(&who));
        tile.map(|tile| (tile.identity.clone(), tile.kind))
    }

    fn person(identity: &str) -> Option<(String, Kind)> {
        Some((identity.to_owned(), Kind::Person))
    }

    #[test]
    fn whoever_spoke_last_stays() {
        let (mut focus, call) = (Focus::default(), with(&["me", "ana", "sam"]));
        assert_eq!(who(&mut focus, &call, &[]), person("ana#1"));
        assert_eq!(who(&mut focus, &call, &["sam#1"]), person("sam#1"));
        assert_eq!(who(&mut focus, &call, &[]), person("sam#1"));
        assert_eq!(who(&mut focus, &call, &["ana#1", "sam#1"]), person("sam#1"));
        // One's own voice moves nothing.
        assert_eq!(who(&mut focus, &call, &["me#1"]), person("sam#1"));
        assert_eq!(who(&mut focus, &with(&["me", "ana"]), &[]), person("ana#1"));
    }

    #[test]
    fn a_shared_screen_comes_first_and_a_camera_before_none() {
        let (mut focus, mut call) = (Focus::default(), with(&["me", "ana", "sam"]));
        call.participants[2].media.camera = true;
        assert_eq!(who(&mut focus, &call, &[]), person("sam#1"));
        call.sharer = Some(id("ana"));
        let share = Some(("ana#1".to_owned(), Kind::Share));
        assert_eq!(who(&mut focus, &call, &["sam#1"]), share);
        // One's own screen would be a picture of itself.
        call.sharer = Some(id("me"));
        assert_eq!(who(&mut focus, &call, &[]), person("sam#1"));
    }

    #[test]
    fn nobody_else_is_nobody() {
        let mut focus = Focus::default();
        assert_eq!(who(&mut focus, &with(&["me"]), &["me#1"]), None);
        assert_eq!(focus.look(None, &id("me"), |_| true), None);
    }
}
