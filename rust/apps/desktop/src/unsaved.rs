//! What somebody wrote and no server has, in every feature. Signing out and deleting the account
//! take all of it from this computer, so the question before that names it. Everything else
//! leaves it where it is, except for what only the memory has: that goes with the app. If a session
//! ends, the features let go of it too, and the app keeps it for whoever signs in again.
//!
//! **Whoever keeps words has a [`Place`] here,** and each has to say all of it. A test looks through the
//! code for others.
use aulora_api::Id;
use aulora_conversation::is_written;
use aulora_storage::{Result, Risk, Store, Why};
use gpui::App;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

/// A feature that keeps such words. Add yours to [`PLACES`].
struct Place {
    /// The crates that write its drafts into the store.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a test reads the code of these")
    )]
    crates: &'static [&'static str],
    /// What people call it, at the end of "What isn’t saved yet in". Nothing if the question names it
    /// in another way.
    names: &'static [&'static str],
    /// Whether the store has any, also if nobody has looked there since the start. An error
    /// means that nobody knows. It runs in the store's thread.
    store: fn(&Store, &Id) -> Result<bool>,
    /// Stands for what is there now, in the account with this number. Another number after each
    /// change.
    mark: fn(u64, &App) -> Option<u64>,
    /// The same for what only the memory has, for whatever reason: the store refused it, or couldn't
    /// say what is there, so that nobody gave it anything. The store itself can't know of that. It is
    /// asked once every model has handed over all that it had, and has heard what came of it.
    unwritten: fn(u64, &App) -> Option<u64>,
    /// These words themselves, for copying. Also if the session has just ended, and then it may be
    /// something too that the store is only about to take.
    words: fn(u64, &App) -> Vec<Words>,
    /// Whether these can be in this draft, by its stream and its slot.
    fits: fn(&str, &str) -> bool,
    /// The slots of its drafts that nobody has written.
    own: &'static [&'static str],
}

/// Words, and whom they are about if that is all that tells them from the others of the feature.
type Words = (Option<Id>, String);

/// Those of a feature that doesn't say more of them.
fn plain(words: Vec<String>) -> Vec<Words> {
    words.into_iter().map(|text| (None, text)).collect()
}

/// Something that only the memory has, and where it belongs. So nobody takes it for saved because the
/// same words are somewhere else.
pub struct Unkept {
    pub text: String,
    about: Option<Id>,
    place: &'static Place,
}

const COUNT: usize = 6;
static PLACES: [Place; COUNT] = [
    Place {
        crates: &["notebook"],
        names: &["notes"],
        store: |store, _| aulora_desktop_notes::has_unsaved(store),
        mark: aulora_desktop_notes::unsaved_mark,
        unwritten: aulora_desktop_notes::unwritten_mark,
        words: |account, cx| plain(aulora_desktop_notes::unwritten_words(account, cx)),
        fits: |stream, _| stream == "notes",
        own: &aulora_desktop_notes::OWN_SLOTS,
    },
    // Those about people.
    Place {
        crates: &["desktop-people"],
        names: &["notes"],
        store: |store, me| aulora_desktop_people::has_unsaved(store, &format!("user:{me}")),
        mark: aulora_desktop_people::unsaved_mark,
        unwritten: aulora_desktop_people::unwritten_mark,
        words: |account, cx| {
            let notes = aulora_desktop_people::unwritten_notes(account, cx).into_iter();
            notes.map(|(about, text)| (Some(about), text)).collect()
        },
        // Each of them says whom it is about.
        fits: |_, _| false,
        own: &[],
    },
    Place {
        crates: &["boards"],
        names: &["boards"],
        store: |store, _| aulora_desktop_board::has_unsaved(store),
        mark: aulora_desktop_board::unsaved_mark,
        unwritten: aulora_desktop_board::unwritten_mark,
        words: |account, cx| plain(aulora_desktop_board::unwritten_words(account, cx)),
        fits: |stream, _| stream.starts_with("board:"),
        own: &aulora_desktop_board::OWN_SLOTS,
    },
    Place {
        crates: &["drive"],
        names: &["Drive"],
        store: |store, _| aulora_drive::has_unsaved(store),
        mark: aulora_drive_gpui::unsaved_mark,
        unwritten: aulora_drive_gpui::unwritten_mark,
        words: |account, cx| plain(aulora_drive_gpui::unwritten_words(account, cx)),
        fits: |stream, _| stream.starts_with("file:") || stream.starts_with("google:"),
        own: &aulora_drive::OWN_SLOTS,
    },
    Place {
        crates: &["connections"],
        names: &["GitHub", "Calendar", "Meetings"],
        store: aulora_ui_connections::has_unsaved,
        mark: aulora_ui_connections::unsaved_mark,
        unwritten: aulora_ui_connections::unwritten_mark,
        words: |account, cx| plain(aulora_ui_connections::unwritten_words(account, cx)),
        fits: |_, slot| slot.starts_with("connections.draft."),
        own: &aulora_ui_connections::OWN_SLOTS,
    },
    // Messages. The question before signing out has words of its own for them.
    Place {
        crates: &["conversation"],
        names: &[],
        store: |_, _| Ok(false),
        mark: |_, _| None,
        unwritten: crate::people::unwritten_mark,
        // The store can still refuse some that are on their way. `People` waits for that, and hands
        // them over itself.
        words: |_, _| vec![],
        fits: |_, _| false,
        own: &[],
    },
];

/// Which of them have something.
pub type There = [bool; COUNT];

/// The same from the store. Nothing where nobody knows.
pub type Kept = [Option<bool>; COUNT];

pub fn kept(store: &Store, me: &Id) -> Kept {
    PLACES.each_ref().map(|place| (place.store)(store, me).ok())
}

/// What is there now, and the marks of all of it. Each says whose it is and which feature's, because
/// some features only count.
pub fn now(account: u64, cx: &App) -> (There, Vec<u64>) {
    let marks = PLACES.each_ref().map(|place| (place.mark)(account, cx));
    (marks.map(|mark| mark.is_some()), told_apart(account, marks))
}

fn told_apart(account: u64, marks: [Option<u64>; COUNT]) -> Vec<u64> {
    let marks = marks.into_iter().enumerate().filter_map(|(at, mark)| {
        let mut own = DefaultHasher::new();
        (account, at, mark?).hash(&mut own);
        Some(own.finish())
    });
    marks.collect()
}

/// The marks of all that only the memory has, in the same way: first of messages, and then of
/// everything else.
pub fn unwritten(account: u64, cx: &App) -> [Vec<u64>; 2] {
    let marks = PLACES.each_ref();
    let marks = marks.map(|place| Some((place.names, (place.unwritten)(account, cx)?)));
    [true, false].map(|messages| {
        let own = marks.map(|mark| {
            let (names, mark) = mark?;
            (names.is_empty() == messages).then_some(mark)
        });
        told_apart(account, own)
    })
}

/// All words that only the memory has.
pub fn words_of(account: u64, cx: &App) -> Vec<Unkept> {
    let all = PLACES.iter().flat_map(|place| {
        let words = (place.words)(account, cx).into_iter();
        words.map(move |(about, text)| Unkept { text, about, place })
    });
    all.collect()
}

/// Whether the store has exactly this text where it belongs: as the note about that person, or else in a
/// draft of the same feature that was saved since the start, alone or as one text of a form. If nobody
/// can say, it hasn't. Call it in the store's thread.
pub fn holds(store: &Store, own: &Unkept) -> bool {
    if let Some(about) = &own.about {
        let stream = format!("user:{}", store.account().id());
        return aulora_desktop_people::has_note(store, &stream, about, &own.text);
    }
    let mut drafts = store.typed();
    drafts.any(|(stream, slot, _)| {
        if is_own(slot) || !(own.place.fits)(stream, slot) {
            return false;
        }
        let draft = store.long_draft(stream, slot).unwrap_or_default();
        let form = serde_json::from_str::<Value>(&draft);
        draft == own.text || form.is_ok_and(|form| has_text(&form, &own.text))
    })
}

/// Whether one of the texts in a form is exactly this one. The names of its fields are nobody's words.
fn has_text(form: &Value, words: &str) -> bool {
    match form {
        Value::String(text) => text == words,
        Value::Array(all) => all.iter().any(|one| has_text(one, words)),
        Value::Object(all) => all.values().any(|one| has_text(one, words)),
        _ => false,
    }
}

/// Nobody has written what is in this slot.
fn is_own(slot: &str) -> bool {
    let mut features = PLACES.iter().flat_map(|place| place.own);
    slot == crate::workspace::closed::SLOT
        || aulora_client_notices::SLOTS.contains(&slot)
        || features.any(|own| *own == slot)
}

/// What somebody has written since the start and this store has, each as a number that stands for the
/// place and the text. Call it in the store's thread.
pub fn typed(store: &Store) -> BTreeSet<u64> {
    let all = store.typed().filter(|(_, slot, _)| !is_own(slot));
    let marks = all.map(|own| {
        let mut mark = DefaultHasher::new();
        own.hash(&mut mark);
        mark.finish()
    });
    marks.collect()
}

/// What of this store goes with the app, and somebody has written it. Call it in the store's thread.
pub fn risks(store: &Store) -> Vec<Risk> {
    let mut all = store.risks();
    all.retain(|risk| risk.why == Why::Unsent || !is_own(&risk.place));
    // Whoever opens something for editing has a draft before they have changed anything. Only the
    // features know that, and only this store has to ask them.
    if all.iter().any(|risk| risk.why == Why::InMemory) {
        let me = Id::new(store.account().id());
        let has = me.is_none_or(|me| kept(store, &me).iter().any(|has| *has != Some(false)));
        all.retain(|risk| {
            risk.why != Why::InMemory || is_written(store, &risk.stream, &risk.place).unwrap_or(has)
        });
    }
    all
}

/// The sentence for the question. Nothing if there is nothing.
pub fn words(there: There) -> Option<String> {
    let places = PLACES.iter().zip(there).filter(|(_, there)| *there);
    let mut names: Vec<&str> = places.flat_map(|(place, _)| place.names).copied().collect();
    names.dedup();
    let last = names.pop()?;
    let all = if names.is_empty() {
        last.to_owned()
    } else {
        format!("{} or {last}", names.join(", "))
    };
    Some(format!("What isn’t saved yet in {all} will be lost."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    /// Whoever writes drafts can also hold some that it couldn't write. Quitting has forgotten one
    /// feature after the other that way.
    #[test]
    fn everybody_who_writes_words_down_has_a_place_here() {
        /// They write drafts, and hold nothing that the desktop could lose: the store itself, the list
        /// of notices that were shown, and the phones.
        const OTHERS: [&str; 3] = ["storage", "notices", "screens"];
        fn writes(folder: &Path) -> bool {
            let mut all = fs::read_dir(folder).unwrap().map(|own| own.unwrap().path());
            all.any(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if path.is_dir() {
                    return name != "tests" && writes(&path);
                }
                if path.extension().is_none_or(|kind| kind != "rs") || name == "tests.rs" {
                    return false;
                }
                // Git gives Windows other ends of lines.
                let text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                let code = text
                    .split("#[cfg(test)]\nmod tests {")
                    .next()
                    .unwrap_or_default();
                // Stages of tests that aren't called so.
                let is_stage = matches!(&*name, "together.rs" | "fixtures.rs");
                !is_stage
                    && ["save_draft(", "save_long_draft("]
                        .iter()
                        .any(|own| code.contains(own))
            })
        }
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates");
        let all = fs::read_dir(crates).unwrap().map(|own| own.unwrap().path());
        let found = all.filter(|own| own.join("src").is_dir() && writes(&own.join("src")));
        let found = found.map(|own| own.file_name().unwrap().to_string_lossy().into_owned());
        let found: BTreeSet<String> = found.collect();
        let known = PLACES.iter().flat_map(|place| place.crates).chain(&OTHERS);
        let known: BTreeSet<String> = known.map(|own| (*own).to_owned()).collect();
        assert_eq!(found, known, "add a place for it, or say why it needs none");
    }

    /// Words of this feature, by the crate that writes its drafts.
    fn of(feature: &str, about: Option<&str>, text: &str) -> Unkept {
        let mut places = PLACES.iter();
        Unkept {
            text: text.to_owned(),
            about: about.and_then(Id::new),
            place: places.find(|it| it.crates.contains(&feature)).unwrap(),
        }
    }

    /// The place of an event in a calendar says nothing about a note with the same words.
    #[test]
    fn words_are_only_saved_where_they_belong() {
        let owner = aulora_storage::Account::new("https://chat.example.org", "mira").unwrap();
        let (mut store, _) = aulora_storage::fixtures::on_disk(owner);
        store.authorize().unwrap();
        let notes = r#"{"kai":{"base":null,"text":"Lisbon"}}"#;
        let event = r#"{"form":{"title":"Sales","location":"London"}}"#;
        for (slot, text) in [
            ("people.notes", notes),
            ("connections.draft.event", event),
            ("connections.draft.comment.maps#7", "Looks good"),
        ] {
            store.save_long_draft("user:mira", slot, text).unwrap();
        }
        for (own, is_there) in [
            (of("desktop-people", Some("theo"), "London"), false),
            (of("desktop-people", Some("theo"), "Lisbon"), false),
            (of("desktop-people", Some("kai"), "Lisbon"), true),
            (of("connections", None, "London"), true),
            (of("connections", None, "Looks good"), true),
            (of("connections", None, "Lisbon"), false),
            // The name of a field.
            (of("connections", None, "location"), false),
            (of("boards", None, "London"), false),
            (of("notebook", None, "London"), false),
            (of("drive", None, "London"), false),
        ] {
            assert_eq!(holds(&store, &own), is_there, "{}", own.text);
        }
        let _ = store.deny();
        assert!(!holds(&store, &of("desktop-people", Some("kai"), "Lisbon")));
    }

    #[test]
    fn the_question_names_every_place_once() {
        assert_eq!(words([false; COUNT]), None);
        for notes in [[true, false], [false, true], [true, true]] {
            let mut there = [false; COUNT];
            there[..2].copy_from_slice(&notes);
            let said = words(there).unwrap();
            assert_eq!(said, "What isn’t saved yet in notes will be lost.");
        }
        let all = words([true; COUNT]).unwrap();
        let names = "notes, boards, Drive, GitHub, Calendar or Meetings";
        assert_eq!(
            all,
            format!("What isn’t saved yet in {names} will be lost.")
        );
    }
}
