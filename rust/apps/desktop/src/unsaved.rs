//! What somebody wrote and no server has, in every feature. Signing out and deleting the account
//! take all of it from this computer, so the question before that names it. Everything else
//! leaves it where it is.
use aulora_api::Id;
use aulora_storage::{Result, Store};
use gpui::App;

/// A feature that keeps such words. Add yours to [`PLACES`].
struct Place {
    /// What people call it, at the end of "What isn’t saved yet in".
    names: &'static [&'static str],
    /// Whether the store has any, also if nobody has looked there since the start. An error
    /// means that nobody knows. It runs in the store's thread.
    store: fn(&Store, &Id) -> Result<bool>,
    /// Stands for what is there now, in the account with this number. Another number after each
    /// change.
    mark: fn(u64, &App) -> Option<u64>,
}

const COUNT: usize = 5;
static PLACES: [Place; COUNT] = [
    Place {
        names: &["notes"],
        store: |store, _| aulora_desktop_notes::has_unsaved(store),
        mark: aulora_desktop_notes::unsaved_mark,
    },
    // Those about people.
    Place {
        names: &["notes"],
        store: |store, me| aulora_desktop_people::has_unsaved(store, &format!("user:{me}")),
        mark: aulora_desktop_people::unsaved_mark,
    },
    Place {
        names: &["boards"],
        store: |store, _| aulora_desktop_board::has_unsaved(store),
        mark: aulora_desktop_board::unsaved_mark,
    },
    Place {
        names: &["Drive"],
        store: |store, _| aulora_drive::has_unsaved(store),
        mark: aulora_drive_gpui::unsaved_mark,
    },
    Place {
        names: &["GitHub", "Calendar", "Meetings"],
        store: aulora_ui_connections::has_unsaved,
        mark: aulora_ui_connections::unsaved_mark,
    },
];

/// Which of them have something.
pub type There = [bool; COUNT];

/// The same from the store. Nothing where nobody knows.
pub type Kept = [Option<bool>; COUNT];

pub fn kept(store: &Store, me: &Id) -> Kept {
    PLACES.each_ref().map(|place| (place.store)(store, me).ok())
}

/// What is there now, and the marks of all of it.
pub fn now(account: u64, cx: &App) -> (There, Vec<u64>) {
    let marks = PLACES.each_ref().map(|place| (place.mark)(account, cx));
    (
        marks.map(|mark| mark.is_some()),
        marks.into_iter().flatten().collect(),
    )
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
