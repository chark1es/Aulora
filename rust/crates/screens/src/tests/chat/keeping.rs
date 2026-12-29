//! What somebody wrote, on a phone that has no room for it.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use aulora_storage::{
    Error,
    backend::{Address, Backend, Cell, CommitError, Range, Table, Tag, Write},
};

use aulora_settings::{Field, Page};

use super::*;
use crate::{
    paper::Paper,
    people::{Act, Pane as Of, Text},
};

const NOTE: &str = "/v2/query/people.note";
const FULL: &str = "This phone can’t save anything right now.";

/// Then it takes nothing, and everything on it can still be read.
struct Disk {
    cells: MemoryBackend,
    is_full: Arc<AtomicBool>,
}

impl Backend for Disk {
    fn get(&self, at: &Address) -> Result<Option<Cell>, Error> {
        self.cells.get(at)
    }

    fn list(&self, table: Table, scope: &Tag, range: Range) -> Result<Vec<Cell>, Error> {
        self.cells.list(table, scope, range)
    }

    fn commit(&mut self, writes: &[Write]) -> Result<(), CommitError> {
        if self.is_full.load(Relaxed) {
            let error = Error::Storage("the disk is full".into());
            return Err(CommitError::Rejected(error));
        }
        self.cells.commit(writes)
    }

    fn scrub(&mut self) -> Result<(), Error> {
        self.cells.scrub()
    }

    fn durable(&self) -> bool {
        true
    }

    fn blocked(&self) -> bool {
        self.cells.blocked()
    }

    fn block(&mut self) -> Result<(), Error> {
        self.cells.block()
    }

    fn erase(&mut self) -> Result<(), Error> {
        self.cells.erase()
    }

    fn release(&mut self) -> Result<(), Error> {
        self.cells.release()
    }

    fn remove(&mut self) -> Result<(), Error> {
        self.cells.remove()
    }
}

/// Without these, a store keeps nothing on its disk.
struct Keys;

impl KeyProvider for Keys {
    fn wrap(&self, _: &Owner, key: &DataKey) -> Result<Vec<u8>, KeyError> {
        Ok(key.bytes().to_vec())
    }
    fn unwrap(&self, _: &Owner, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Owner) -> Result<(), KeyError> {
        Ok(())
    }
}

impl Phone {
    fn with_disk() -> (Self, Arc<AtomicBool>) {
        let is_full = Arc::new(AtomicBool::new(false));
        let disk = Disk {
            cells: MemoryBackend::default(),
            is_full: is_full.clone(),
        };
        let owner = Owner::new("https://chat.example.org", "mira").unwrap();
        let store = Store::open(disk, Keys, owner, Default::default()).unwrap();
        let account = one_account().0.accounts.all()[0].number;
        let stores = BTreeMap::from([(account, (store, Hands::default()))]);
        (Self::start(stores), is_full)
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
    phone.searches("theo");
    phone.act(&Action::Back);
    phone.pass(1_000);
    phone.act(&Action::OpenSearch(phone.account));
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
