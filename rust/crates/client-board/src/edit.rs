//! Changes to one card, while others change it too.
//!
//! The server takes a change only over the newest revision of the card. So a
//! [`Change`] says what someone wants, and not what the card then looks like:
//! it can go over whatever the card has become. Only if somebody changed the
//! same thing meanwhile does the person have to decide.
use aulora_api::{
    Id,
    board::{Card, ChecklistItem, Link, Priority, UpdateCard},
    decode,
};
use serde::{Deserialize, Serialize};

/// A text that someone is changing, with the one that they began from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Writing {
    pub base: String,
    pub text: String,
}

impl Writing {
    pub fn new(base: &str) -> Self {
        Self {
            base: base.into(),
            text: base.into(),
        }
    }

    /// For the draft in the store. Empty if there is nothing to keep.
    pub fn stored(&self) -> String {
        if self.text == self.base {
            return String::new();
        }
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The same while this text is on its way. Whoever reads the draft finds that one saved, as
    /// a rule, so everything else is a change, also the text from before.
    pub fn stored_over(&self, sent: Option<&str>) -> String {
        match sent {
            Some(sent) if sent != self.text => Self {
                base: sent.into(),
                text: self.text.clone(),
            }
            .stored(),
            _ => self.stored(),
        }
    }

    pub fn restored(draft: &str) -> Option<Self> {
        decode(draft.as_bytes())
    }

    /// Whether somebody else has changed it since, to something else.
    pub fn is_contested(&self, now: &str) -> bool {
        now != self.base && now != self.text
    }

    /// Goes on over the text that is there now. Saving then replaces it.
    pub fn accept(&mut self, now: &str) {
        self.base = now.into();
    }
}

/// One line of the checklist. New ones get an ID from the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemChange {
    Add {
        id: String,
        text: String,
    },
    Tick {
        id: String,
        done: bool,
    },
    Write {
        id: String,
        text: Writing,
    },
    /// Only as long as it says what the person saw when they chose this. They can have opened a
    /// menu or a dialog long before.
    Remove {
        id: String,
        text: String,
    },
    /// In front of another one, or to the end.
    Move {
        id: String,
        before: Option<String>,
    },
}

/// What someone does to a card.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Title(Writing),
    Notes(Writing),
    Item(ItemChange),
    Priority(Priority),
    Start(Option<i64>),
    Due(Option<i64>),
    Estimate(Option<f64>),
    /// Puts a person on the card, or takes them off.
    Person(Id, bool),
    Label(String, bool),
    GithubLink(String, bool),
    Link(Link, bool),
}

/// What to do about a [`Change`] now.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Send(Box<UpdateCard>),
    /// The card is that way already.
    Nothing,
    /// Somebody else changed the same thing. Show theirs, keep what was typed,
    /// and let the person decide.
    Contested,
}

/// The list with or without this one. `None` if that is so already.
fn with<T: Clone + PartialEq>(list: &[T], one: &T, on: bool) -> Option<Vec<T>> {
    if list.contains(one) == on {
        return None;
    }
    let mut next = list.to_vec();
    if on {
        next.push(one.clone());
    } else {
        next.retain(|own| own != one);
    }
    Some(next)
}

/// The list with one of them in front of another, or at the end. `None` if
/// that changes nothing, or if either is gone.
pub(crate) fn moved<T: Clone + PartialEq>(
    list: &[T],
    id: impl Fn(&T) -> &str,
    own: &str,
    before: Option<&str>,
) -> Option<Vec<T>> {
    let mut next = list.to_vec();
    let one = next.remove(next.iter().position(|item| id(item) == own)?);
    let at = match before {
        Some(before) => next.iter().position(|item| id(item) == before)?,
        None => next.len(),
    };
    next.insert(at, one);
    (next != list).then_some(next)
}

impl ItemChange {
    /// `Err` means that somebody changed the same line.
    fn over(&self, list: &[ChecklistItem]) -> Result<Option<Vec<ChecklistItem>>, ()> {
        let find = |id: &str| list.iter().position(|item| item.id == id);
        let mut next = list.to_vec();
        match self {
            Self::Add { id, text } => {
                if find(id).is_some() {
                    return Ok(None);
                }
                next.push(ChecklistItem {
                    id: id.clone(),
                    text: text.clone(),
                    done: false,
                });
            }
            Self::Tick { id, done } => match find(id) {
                Some(at) => next[at].done = *done,
                None => return Ok(None),
            },
            Self::Write { id, text } => match find(id) {
                Some(at) if !text.is_contested(&list[at].text) => {
                    next[at].text.clone_from(&text.text);
                }
                _ => return Err(()),
            },
            Self::Remove { id, text } => match find(id) {
                Some(at) if list[at].text.trim() != text.trim() => return Err(()),
                Some(at) => drop(next.remove(at)),
                None => return Ok(None),
            },
            Self::Move { id, before } => {
                return Ok(moved(list, |item| &item.id, id, before.as_deref()));
            }
        }
        Ok((next != list).then_some(next))
    }
}

impl Change {
    /// The command for this change over the card as it is `now`. `seen` is the
    /// card that the person was looking at.
    pub fn over(&self, seen: &Card, now: &Card) -> Next {
        let mut next = UpdateCard::new(now.summary.id.clone(), now.summary.revision);
        let (old, new) = (&seen.summary, &now.summary);
        // For what one picks: somebody else has picked something else meanwhile.
        macro_rules! pick {
            ($field:ident, $wanted:expr) => {{
                let wanted = *$wanted;
                if new.$field == wanted {
                    return Next::Nothing;
                }
                if new.$field != old.$field {
                    return Next::Contested;
                }
                next.$field = Some(wanted);
            }};
        }
        macro_rules! write {
            ($field:ident, $writing:expr, $now:expr) => {{
                if $writing.text == $now {
                    return Next::Nothing;
                }
                if $writing.is_contested(&$now) {
                    return Next::Contested;
                }
                next.$field = Some($writing.text.clone());
            }};
        }
        macro_rules! list {
            ($field:ident, $list:expr, $one:expr, $on:expr) => {{
                next.$field = with($list, $one, *$on);
                if next.$field.is_none() {
                    return Next::Nothing;
                }
            }};
        }
        match self {
            Self::Title(writing) => write!(title, writing, new.title),
            Self::Notes(writing) => write!(notes, writing, now.notes),
            Self::Item(change) => match change.over(&now.checklist) {
                Ok(Some(list)) => next.checklist = Some(list),
                Ok(None) => return Next::Nothing,
                Err(()) => return Next::Contested,
            },
            Self::Priority(wanted) => pick!(priority, wanted),
            Self::Start(wanted) => pick!(start_at, wanted),
            Self::Due(wanted) => pick!(due_at, wanted),
            Self::Estimate(wanted) => pick!(estimate_minutes, wanted),
            Self::Person(user, on) => list!(assignees, &new.assignees, user, on),
            Self::Label(label, on) => list!(labels, &new.labels, label, on),
            Self::GithubLink(link, on) => list!(github_links, &now.github_links, link, on),
            Self::Link(link, on) => list!(links, &now.links, link, on),
        }
        Next::Send(Box::new(next))
    }
}

/// The card once the server has carried this out. It has the old revision.
pub(crate) fn applied(card: &Card, change: &UpdateCard) -> Card {
    let mut next = card.clone();
    macro_rules! take {
        ($($field:ident => $($place:ident).+),+ $(,)?) => {
            $(if let Some(value) = &change.$field {
                next.$($place).+.clone_from(value);
            })+
        };
    }
    take! {
        title => summary.title,
        notes => notes,
        checklist => checklist,
        github_links => github_links,
        links => links,
        labels => summary.labels,
        assignees => summary.assignees,
        priority => summary.priority,
        start_at => summary.start_at,
        due_at => summary.due_at,
        estimate_minutes => summary.estimate_minutes,
    }
    let summary = &mut next.summary;
    summary.has_notes = !next.notes.trim().is_empty();
    summary.checklist_done = next.checklist.iter().filter(|item| item.done).count();
    summary.checklist_total = next.checklist.len();
    summary.links = next.links.len() + next.github_links.len();
    next
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::live::tests::{id, summary};

    pub fn item(id: &str, text: &str, done: bool) -> ChecklistItem {
        ChecklistItem {
            id: id.into(),
            text: text.into(),
            done,
        }
    }

    pub fn card() -> Card {
        Card {
            board: id("b"),
            summary: summary("a", "todo"),
            notes: "Bring nails".into(),
            checklist: vec![item("1", "Ladder", false), item("2", "Rope", false)],
            github_links: vec![],
            links: vec![],
            files: vec![],
        }
    }

    fn sent(next: Next) -> UpdateCard {
        match next {
            Next::Send(command) => *command,
            other => panic!("{other:?}"),
        }
    }

    fn write(base: &str, text: &str) -> Writing {
        Writing {
            base: base.into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_change_goes_over_what_others_did_elsewhere_on_the_card() {
        let (seen, mut now) = (card(), card());
        now.summary.revision = 4;
        now.summary.title = "Repair the roof".into();
        now.summary.due_at = Some(7);
        let change = Change::Notes(write("Bring nails", "Bring nails and tar"));
        let mut expected = UpdateCard::new(id("a"), 4);
        expected.notes = Some("Bring nails and tar".into());
        assert_eq!(sent(change.over(&seen, &now)), expected);
        // Clearing something is a change too, and here it is so already.
        assert_eq!(Change::Start(None).over(&seen, &now), Next::Nothing);
        let start = sent(Change::Start(Some(3)).over(&seen, &now));
        assert_eq!((start.start_at, start.due_at), (Some(Some(3)), None));
    }

    #[test]
    fn a_draft_during_a_save_is_what_was_typed_after_it() {
        let mut own = write("Bring nails", "Bring tar");
        assert_eq!(own.stored_over(Some("Bring tar")), own.stored());
        own.text = "Bring nails".into();
        assert_eq!(own.stored(), "");
        let kept = Writing::restored(&own.stored_over(Some("Bring tar")));
        assert_eq!(kept, Some(write("Bring tar", "Bring nails")));
        assert_eq!(own.stored_over(None), "");
    }

    #[test]
    fn the_same_thing_has_to_be_decided() {
        let (seen, mut now) = (card(), card());
        now.notes = "Bring screws".into();
        now.summary.due_at = Some(9);
        now.summary.priority = Priority::High;
        let mut writing = write("Bring nails", "Bring tar");
        for change in [
            Change::Notes(writing.clone()),
            Change::Due(Some(8)),
            Change::Priority(Priority::Low),
        ] {
            assert_eq!(change.over(&seen, &now), Next::Contested, "{change:?}");
        }
        // Both picked the same.
        assert_eq!(Change::Due(Some(9)).over(&seen, &now), Next::Nothing);
        let same = Change::Notes(write("Bring nails", "Bring screws"));
        assert_eq!(same.over(&seen, &now), Next::Nothing);
        // Someone who has seen the other text may replace it.
        writing.accept(&now.notes);
        let next = sent(Change::Notes(writing).over(&seen, &now));
        assert_eq!(next.notes.as_deref(), Some("Bring tar"));
    }

    #[test]
    fn people_and_labels_come_and_go_one_by_one() {
        let (seen, mut now) = (card(), card());
        now.summary.assignees = vec![id("mira")];
        now.summary.labels = vec!["wet".into()];
        let theo = sent(Change::Person(id("theo"), true).over(&seen, &now));
        assert_eq!(theo.assignees, Some(vec![id("mira"), id("theo")]));
        let mira = sent(Change::Person(id("mira"), false).over(&seen, &now));
        assert_eq!(mira.assignees, Some(vec![]));
        let wet = Change::Label("wet".into(), true);
        assert_eq!(wet.over(&seen, &now), Next::Nothing);
        let dry = Change::Label("dry".into(), false);
        assert_eq!(dry.over(&seen, &now), Next::Nothing);
    }

    #[test]
    fn two_people_work_on_one_checklist() {
        let seen = card();
        let mut now = card();
        now.checklist[0].done = true;
        now.checklist.push(item("3", "Tar", false));
        let over = |change| Change::Item(change).over(&seen, &now);
        let list = |change| sent(over(change)).checklist.unwrap();
        let (id, done) = ("2".to_owned(), true);
        let next = list(ItemChange::Tick { id, done });
        assert!(next[0].done && next[1].done && next.len() == 3);
        let id = "4".to_owned();
        let text = "Brush".to_owned();
        assert_eq!(list(ItemChange::Add { id, text })[3].text, "Brush");
        let (id, before) = ("3".to_owned(), Some("1".to_owned()));
        let next = list(ItemChange::Move { id, before });
        assert_eq!(next.iter().map(|i| &*i.id).collect::<String>(), "312");
        let (id, text) = ("1".to_owned(), "Ladder".to_owned());
        assert_eq!(list(ItemChange::Remove { id, text }).len(), 2);
        let (id, text) = ("2".to_owned(), write("Rope", "Long rope"));
        assert_eq!(list(ItemChange::Write { id, text })[1].text, "Long rope");
        // What is gone can't be ticked, and new words for it aren't lost.
        let id = || "gone".to_owned();
        let done = true;
        assert_eq!(over(ItemChange::Tick { id: id(), done }), Next::Nothing);
        let text = "Ladder".to_owned();
        assert_eq!(over(ItemChange::Remove { id: id(), text }), Next::Nothing);
        let text = write("Rope", "Long rope");
        assert_eq!(over(ItemChange::Write { id: id(), text }), Next::Contested);
        let (id, text) = ("2".to_owned(), write("Cord", "Long rope"));
        assert_eq!(over(ItemChange::Write { id, text }), Next::Contested);
    }

    #[test]
    fn a_line_with_new_words_isnt_removed_with_the_old_ones() {
        let mut now = card();
        let remove = |id: &str, text: &str| {
            let (id, text) = (id.to_owned(), text.to_owned());
            Change::Item(ItemChange::Remove { id, text })
        };
        now.checklist[0].text = "Long ladder".into();
        now.checklist[1].done = true;
        // Also if the new words were here already when they chose, in a dialog with the old ones.
        for seen in [&card(), &now] {
            assert_eq!(remove("1", "Ladder").over(seen, &now), Next::Contested);
            // Whoever has seen the new words means them.
            let left = sent(remove("1", "Long ladder").over(seen, &now));
            assert_eq!(left.checklist.unwrap(), [item("2", "Rope", true)]);
            // A tick changes nothing about what the line says.
            let left = sent(remove("2", "Rope").over(seen, &now));
            let wanted = [item("1", "Long ladder", false)];
            assert_eq!(left.checklist.unwrap(), wanted);
        }
    }

    #[test]
    fn a_draft_remembers_what_it_began_from() {
        let mut writing = Writing::new("Bring nails");
        assert_eq!(writing.stored(), "");
        writing.text = "Bring \"tar\"\n".into();
        assert_eq!(Writing::restored(&writing.stored()), Some(writing.clone()));
        assert!(!writing.is_contested("Bring nails"));
        assert!(writing.is_contested("Bring screws"));
        assert_eq!(Writing::restored(""), None);
        assert_eq!(Writing::restored("half a thought"), None);
    }

    #[test]
    fn a_card_shows_what_is_on_its_way() {
        let mut change = UpdateCard::new(id("a"), 1);
        change.checklist = Some(vec![item("1", "Ladder", true)]);
        change.notes = Some(" ".into());
        change.due_at = Some(Some(5));
        let next = applied(&card(), &change);
        let summary = &next.summary;
        assert_eq!((summary.checklist_done, summary.checklist_total), (1, 1));
        assert_eq!((summary.has_notes, summary.due_at), (false, Some(5)));
        assert_eq!(summary.title, card().summary.title);
    }
}
