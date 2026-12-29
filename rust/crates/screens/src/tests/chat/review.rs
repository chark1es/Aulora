//! The offline demo for the stores, with the real client and nothing in between.

use super::*;
use crate::{files::Chore, pictures::What};

impl Phone {
    /// Without any account, and with a server only in the phone itself.
    fn for_review(saved: Saved) -> Self {
        let (client, out) = started(Ok(saved));
        let mut phone = Self {
            client,
            stores: BTreeMap::new(),
            account: 0,
            socket: 0,
            ticks: 0,
            has_clock: false,
            seqs: BTreeMap::new(),
            out: vec![],
            errands: vec![],
            is_slow: false,
            held: vec![],
        };
        phone.settle(out);
        phone
    }

    fn fill_in(&mut self, fields: &[(Kind, &str)]) {
        self.call(|client, now| client.act(&Action::Continue, &typed(fields), now));
    }

    fn in_the_demo() -> Self {
        let mut phone = Self::for_review(Saved::default());
        phone.fill_in(&[(Kind::Address, "demo.aulora.example")]);
        assert_eq!(
            view(&mut phone.client).shape.fields,
            [Kind::Email, Kind::Password]
        );
        phone.fill_in(&[(Kind::Email, "review@example.org"), (Kind::Password, "any")]);
        phone.account = phone.client.accounts.all()[0].number;
        phone
    }

    fn open_general(&mut self) {
        self.act(&Action::OpenChannel(self.account, id("general")));
    }
}

#[test]
fn whoever_reviews_the_app_sees_a_workspace_and_nothing_leaves_the_phone() {
    let mut phone = Phone::in_the_demo();
    let list = view(&mut phone.client);
    assert_eq!(
        (list.shape.title.as_str(), list.status),
        ("Acme Studio", None)
    );
    let titles = titles(&mut phone.client);
    for name in ["general", "design", "announcements", "Sam Chen"] {
        assert!(
            titles.iter().any(|title| title == name),
            "{name}: {titles:?}"
        );
    }
    // Three channels and two conversations, with a heading above each kind.
    assert_eq!(titles.len(), 7, "{titles:?}");
    // The thread is at its first message, and not among the others.
    phone.open_general();
    assert_eq!(phone.rows().len(), 2);

    // Writing, answering and reacting work as everywhere.
    phone.write("Hello from the review");
    phone.send();
    assert_eq!(phone.rows().len(), 3);
    assert!(
        phone
            .client
            .rooms
            .talks(phone.account)
            .unwrap()
            .unsent()
            .is_empty()
    );
    let room = phone.room();
    let talk = phone.client.rooms.get(room.account, &room.channel).unwrap();
    assert_eq!(talk.draft(&Slot::Channel), "");
    phone.does("explore", Does::React("🎉".into(), true));
    phone.does("explore", Does::Thread);
    let thread = Room {
        thread: Some(id("explore")),
        ..phone.room()
    };
    assert_eq!(view(&mut phone.client).shape.room, Some(thread.clone()));
    let now = phone.now();
    assert!(phone.client.board(&thread, now).unwrap().keys.len() >= 2);

    let leaves = |one: &&Do| !matches!(one, Do::Keep { .. } | Do::Wake { .. } | Do::Recall);
    assert_eq!(
        phone.out.iter().filter(leaves).count(),
        0,
        "{:?}",
        phone.out
    );
}

#[test]
fn the_demo_is_there_again_after_a_restart_with_a_store_from_before() {
    let mut phone = Phone::in_the_demo();
    phone.open_general();
    phone.write("Gone with the app");
    phone.send();
    assert_eq!(phone.rows().len(), 3);
    let saved = phone.out.iter().rev().find_map(|one| match one {
        Do::Keep { saved, .. } => Some(saved.clone()),
        _ => None,
    });
    let mut next = Phone::for_review(saved.unwrap());
    next.account = next.client.accounts.all()[0].number;
    assert_eq!(view(&mut next.client).shape.title, "Acme Studio");
    next.open_general();
    assert_eq!(next.rows().len(), 2);
}

#[test]
fn what_the_demo_has_not_says_so() {
    let mut phone = Phone::in_the_demo();
    // A real server beside it is asked over the network, as always.
    phone.act(&Action::Switch);
    phone.act(&Action::AddWorkspace);
    phone.out.clear();
    phone.fill_in(&[(Kind::Address, "chat.example.org")]);
    assert!(
        matches!(phone.out[..], [Do::Check { .. }]),
        "{:?}",
        phone.out
    );
    phone.act(&Action::Back);
    // Signing out leaves nothing behind.
    phone.act(&Action::SignOut(phone.account));
    assert!(phone.client.accounts.all().is_empty());
    assert_eq!(view(&mut phone.client).shape.fields, [Kind::Address]);
}

#[test]
fn the_demo_has_a_film_and_a_sound_that_come_whole() {
    let mut phone = Phone::in_the_demo();
    phone.act(&Action::OpenChannel(phone.account, id("design")));
    let room = Room {
        channel: id("design"),
        ..phone.room()
    };
    for file in ["review-film", "review-sound"] {
        let does = Does::OpenFile(id(file));
        phone.act(&Action::Message(room.clone(), id("media"), does));
        let shape = view(&mut phone.client).shape;
        let words: Vec<_> = shape.buttons.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(words, ["Play", "Save"], "{}", shape.title);
        phone.act(&Action::Play(phone.account, What::message(&id(file))));
        let parts = phone
            .client
            .chores()
            .into_iter()
            .filter_map(|chore| match chore {
                Chore::Part { part, .. } => Some(part),
                _ => None,
            });
        let parts: Vec<_> = parts.collect();
        // It fits into one part, so nobody waits for a second one.
        let [part] = &parts[..] else {
            panic!("{} parts", parts.len())
        };
        let bytes = part.bytes.as_ref().unwrap();
        assert!(part.is_last && bytes.0.len() > 400_000);
        phone.act(&Action::Back);
    }
}
