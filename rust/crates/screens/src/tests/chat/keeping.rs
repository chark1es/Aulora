//! What somebody wrote, on a phone that has no room for it.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use aulora_settings::{Field, Page};
use aulora_storage::{
    MAX_DRAFT,
    fixtures::{Lease, on_disk, with_lease},
};

use super::*;
use crate::{
    paper::Paper,
    people::{Act, Pane as Of, Text},
};

const NOTE: &str = "/v2/query/people.note";
const FULL: &str = "This phone can’t save anything right now.";

impl Phone {
    fn with_disk() -> (Self, Arc<AtomicBool>) {
        let owner = Owner::new("https://chat.example.org", "mira").unwrap();
        let (store, is_full) = on_disk(owner);
        let account = one_account().0.accounts.all()[0].number;
        let stores = BTreeMap::from([(account, (store, Hands::default()))]);
        (Self::start(stores), is_full)
    }

    /// Its store can't be read any more once the lease has run out.
    fn with_lease() -> (Self, Lease) {
        let owner = Owner::new("https://chat.example.org", "mira").unwrap();
        let (store, lease) = with_lease(owner);
        let account = one_account().0.accounts.all()[0].number;
        let stores = BTreeMap::from([(account, (store, Hands::default()))]);
        (Self::start(stores), lease)
    }

    fn opens_note(&mut self) -> Paper {
        let theo = id("theo");
        self.act(&Action::People(
            self.account,
            Act::Open(Of::Note(theo.clone())),
        ));
        self.answer(NOTE, Value::Null);
        Paper::People(Text::Note(theo))
    }

    fn note(&mut self) -> String {
        let paper = self.opens_note();
        let field = self.sheet(&paper).fields.remove(0);
        field.fill.map(|fill| fill.text).unwrap_or_default()
    }

    /// Whether the app has said it since the last call.
    fn is_warned(&mut self) -> bool {
        let said = self.client.notice.take();
        said.is_some_and(|said| said.starts_with(FULL))
    }
}

#[test]
fn a_note_that_the_disk_did_not_take_is_written_down_once_it_has_room() {
    for goes_away in [false, true] {
        let (mut phone, is_full) = Phone::with_disk();
        let paper = phone.opens_note();
        is_full.store(true, Relaxed);
        phone.put(&paper, 0, "Moves in May");
        phone.pass(400);
        assert!(phone.is_warned());
        // Nobody has to read it again with each try.
        phone.pass(5_000);
        assert!(!phone.is_warned());

        is_full.store(false, Relaxed);
        if goes_away {
            phone.is_left();
        } else {
            phone.pass(5_000);
        }
        assert_eq!(phone.again().note(), "Moves in May");
    }
}

#[test]
fn the_newest_words_are_the_ones_that_stay() {
    let (mut phone, is_full) = Phone::with_disk();
    let paper = phone.opens_note();
    phone.put(&paper, 0, "Moves in May");
    phone.pass(400);
    is_full.store(true, Relaxed);
    phone.put(&paper, 0, "Moves in June");
    phone.pass(400);
    // This is what the store has, so there is nothing to try again.
    phone.put(&paper, 0, "Moves in May");
    is_full.store(false, Relaxed);
    phone.pass(5_000);
    assert_eq!(phone.again().note(), "Moves in May");
}

#[test]
fn searches_that_were_cleared_stay_away() {
    let (mut phone, is_full) = Phone::with_disk();
    phone.searches("general");
    // Only a search that led somewhere is remembered.
    phone.press("general");
    phone.act(&Action::Back);
    phone.pass(1_000);
    phone.call(|client, now| client.search("", now));
    is_full.store(true, Relaxed);
    phone.press("Clear recent searches");
    phone.pass(1_000);
    assert!(phone.is_warned());
    is_full.store(false, Relaxed);
    phone.pass(5_000);
    let mut phone = phone.again();
    phone.act(&Action::OpenSearch(phone.account));
    assert!(titles(&mut phone.client).is_empty());
}

/// The profile of this person, which another part keeps.
#[test]
fn a_setting_that_is_not_saved_is_written_down_later_too() {
    let (mut phone, is_full) = Phone::with_disk();
    let fields = vec![Field::Name, Field::About];
    let paper = Paper::Setting(Page::Profile, fields);
    is_full.store(true, Relaxed);
    phone.put(&paper, 1, "Likes huts");
    phone.pass(400);
    assert!(phone.is_warned());
    is_full.store(false, Relaxed);
    phone.pass(5_000);
    let phone = phone.again();
    let desk = phone.client.sections.setting.of(phone.account).unwrap();
    assert!(desk.keep(&Page::Profile).unwrap().contains("Likes huts"));
}

/// The phone was without a connection for so long that nothing on it may be read at the start.
#[test]
fn older_words_stand_beside_those_from_before_they_could_be_read() {
    let (mut phone, lease) = Phone::with_lease();
    let note = Paper::People(Text::Note(id("theo")));
    let reason = Paper::People(Text::Reason(id("theo")));
    let profile = Paper::Setting(Page::Profile, vec![Field::Name, Field::About]);
    phone.put(&note, 0, "Moves in May");
    phone.put(&reason, 0, "Too loud");
    phone.put(&profile, 1, "Likes huts");
    phone.pass(400);

    lease.runs_out();
    let mut phone = phone.again_without_network();
    phone.put(&note, 0, "Has a boat");
    phone.put(&reason, 0, "Again");
    phone.put(&profile, 1, "And maps");
    phone.pass(400);
    // With the connection, the store may be read again.
    phone.hear(welcome());
    phone.pass(5_000);
    phone.pass(5_000);
    let mut phone = phone.again();
    let account = phone.account;
    let about = phone.client.sections.setting.of(account).unwrap();
    assert!(
        about
            .keep(&Page::Profile)
            .unwrap()
            .contains("Likes huts And maps")
    );
    assert_eq!(phone.note(), "Moves in May Has a boat");
    let fill = phone.sheet(&reason).fields.remove(0).fill;
    assert_eq!(fill.unwrap().text, "Too loud Again");
}

/// The same if they leave the app before it has asked for the older ones again. The system can end
/// it right after that, so nothing waits for a pause.
#[test]
fn whoever_leaves_before_older_words_were_read_keeps_both() {
    let (mut phone, lease) = Phone::with_lease();
    let note = Paper::People(Text::Note(id("theo")));
    phone.put(&note, 0, "Moves in May");
    phone.pass(400);
    lease.runs_out();
    let mut phone = phone.again_without_network();
    phone.put(&note, 0, "Has a boat");
    phone.pass(400);
    phone.hear(welcome());
    phone.is_left();
    // An app lets the client look at the time whenever a store has answered.
    phone.pass(0);
    assert_eq!(phone.again().note(), "Moves in May Has a boat");
}

/// Before the store has said what an earlier run left.
fn slow_start(phone: Phone) -> (Phone, Vec<Do>) {
    let (client, out) = one_account();
    let stores = phone.stores.into_iter();
    let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
    (Phone::before(client, &out, stores.collect()), out)
}

#[test]
fn searches_that_were_cleared_before_the_store_was_read_stay_away_too() {
    let mut phone = Phone::new();
    phone.searches("general");
    phone.press("general");
    phone.pass(1_000);
    let (mut phone, out) = slow_start(phone);
    let (account, now) = (phone.account, phone.now());
    let forget = Action::ForgetSearches(account);
    phone.client.act(&forget, &Typed::default(), now);
    phone.settle(out);
    assert!(phone.client.sections.searches.of(account).is_empty());
    phone.pass(1_000);
    let phone = phone.again();
    let searches = &phone.client.sections.searches;
    assert!(searches.of(phone.account).is_empty());
}

#[test]
fn nobody_says_that_there_is_nothing_before_the_store_has_said_so() {
    let (mut phone, out) = slow_start(Phone::new());
    let known = |phone: &Phone| {
        let sections = &phone.client.sections;
        let people = sections.people.has_words(phone.account);
        (people, sections.setting.is_read(phone.account))
    };
    assert_eq!(known(&phone), (None, false));
    phone.settle(out);
    assert_eq!(known(&phone), (Some(false), true));
}

/// More than a draft can have. What was there before stays until all of it is written.
#[test]
fn a_large_workspace_is_there_without_a_connection_too() {
    let mut channels: Vec<Value> = (0..2_001)
        .map(|at| {
            let mut hall = channel(&format!("hall{at}"), "text", at);
            hall["topic"] = json!("a".repeat(600));
            hall
        })
        .collect();
    channels.push(channel("general", "text", 3_000));
    for one in &mut channels {
        one["permissions"] = json!(Permissions::ALL);
    }
    let has = |phone: &mut Phone, title: &str| titles(&mut phone.client).contains(&title.into());
    let (mut phone, is_full) = Phone::with_disk();
    phone.pass(5_000);
    is_full.store(true, Relaxed);
    phone.hear(snapshot("workspace", workspace(&[], &channels)));
    assert!(has(&mut phone, "hall2000"));
    phone.pass(5_000);
    let mut phone = phone.again_without_network();
    assert!(has(&mut phone, "general") && !has(&mut phone, "hall2000"));

    is_full.store(false, Relaxed);
    phone.hear(welcome());
    phone.hear(snapshot("user:mira", user(true, &[], false)));
    phone.hear(snapshot("workspace", workspace(&[], &channels)));
    phone.pass(5_000);
    let store = &phone.stores[&phone.account].0;
    let kept = store.long_draft("user:mira", "lists").unwrap();
    assert!(kept.len() > MAX_DRAFT, "{} bytes are no test", kept.len());
    let mut phone = phone.again_without_network();
    assert!(has(&mut phone, "hall0") && has(&mut phone, "hall2000"));
}
