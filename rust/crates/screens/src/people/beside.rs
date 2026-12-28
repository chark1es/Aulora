//! People beside what they wrote: their picture, whether they are there, and the color of their
//! name. Whoever wrote something in a room that is open is asked for by itself.

use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_account::Lists;
use aulora_api::{Id, people::Person};
use aulora_people::{colors, name};
use aulora_tokens::Scheme;

use super::face;
use crate::{Client, channels::backgrounds, chat::Room, rooms::Rooms, view::Face};

/// The color of a name, `#rrggbb`: the one that was chosen, or the nearest shade of it that can
/// be read there on everything that a name stands on. Without one, it looks like any other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Ink {
    pub light: Option<String>,
    pub dark: Option<String>,
}

/// From their highest role that has a color.
fn ink(lists: &Lists, person: &Person) -> Option<Ink> {
    let member = person.member.as_ref()?;
    let held = lists.roles().iter();
    let held = held.filter(|role| member.roles.contains(&role.id));
    let colored = held.filter_map(|role| {
        let color = colors::parse(role.color.as_deref()?)?;
        Some((role.position, color))
    });
    let (_, color) = colored.max_by_key(|(position, _)| *position)?;
    let on = |scheme| colors::shade(color, &backgrounds(scheme)).map(colors::hex);
    Some(Ink {
        light: on(Scheme::Light),
        dark: on(Scheme::Dark),
    })
}

/// Everyone who wrote what this room has now.
pub(super) fn authors(rooms: &Rooms, room: &Room) -> BTreeSet<Id> {
    let talk = rooms.get(room.account, &room.channel);
    let line = talk.and_then(|talk| match &room.thread {
        Some(root) => talk.thread(root).map(|thread| &thread.line),
        None => Some(talk.messages()),
    });
    let Some(line) = line else {
        return BTreeSet::new();
    };
    let rows = (0..line.len()).filter_map(|at| line.row(at));
    rows.map(|row| row.message.author.clone()).collect()
}

/// Everyone who wrote one of the pinned messages there.
pub(super) fn pinners(rooms: &Rooms, room: &Room) -> BTreeSet<Id> {
    let pinned = rooms.get(room.account, &room.channel).into_iter();
    let messages = pinned.flat_map(|talk| &talk.pinned().messages);
    messages.map(|message| message.author.clone()).collect()
}

impl Client {
    /// What stands for this person, as far as it is known: the generated picture, and no
    /// status, for somebody unknown.
    pub fn face(&self, account: u64, user: &Id) -> Option<Face> {
        let own = self.accounts.account(account)?;
        let people = &self.sections.people.of(account)?.people;
        let person = people.person(user);
        let called = person.map_or_else(|| own.lists.called(user), name);
        Some(face(own, people, user, called))
    }

    /// The color of this person's name. Nothing if no role of theirs has one.
    pub fn ink(&self, account: u64, user: &Id) -> Option<Ink> {
        let lists = &self.accounts.account(account)?.lists;
        let people = &self.sections.people.of(account)?.people;
        ink(lists, people.person(user)?)
    }

    /// Another number whenever [`Client::face`] or [`Client::ink`] says something else.
    pub fn look_of(&self, account: u64, user: &Id) -> u64 {
        let mut all = DefaultHasher::new();
        if let Some(face) = self.face(account, user) {
            (face.picture, face.status).hash(&mut all);
        }
        self.ink(account, user).hash(&mut all);
        all.finish()
    }
}
