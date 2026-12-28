//! Two people who edit the same card.
use aulora_api::board::{Card, UpdateCard};

/// What of a card one person changes at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Notes,
    Checklist,
    GithubLinks,
    Links,
    Labels,
    Assignees,
    Priority,
    Start,
    Due,
    Estimate,
}

/// After the answer `Conflict`: the same change over the card as it is `now`,
/// if nobody touched the same fields since `base`, which it was made from.
/// Otherwise the fields to decide. Keep what was typed until then.
///
/// A field that both changed to the same value needs no decision.
pub fn again(change: &UpdateCard, base: &Card, now: &Card) -> Result<UpdateCard, Vec<Field>> {
    let mut next = change.clone();
    next.revision = now.summary.revision;
    let mut both = vec![];
    macro_rules! compare {
        ($name:ident, $field:expr, $base:expr, $now:expr) => {
            if let Some(wanted) = &change.$name {
                if $now == *wanted {
                    next.$name = None;
                } else if $now != $base {
                    both.push($field);
                }
            }
        };
    }
    let (old, new) = (&base.summary, &now.summary);
    compare!(title, Field::Title, old.title, new.title);
    compare!(notes, Field::Notes, base.notes, now.notes);
    compare!(checklist, Field::Checklist, base.checklist, now.checklist);
    compare!(
        github_links,
        Field::GithubLinks,
        base.github_links,
        now.github_links
    );
    compare!(links, Field::Links, base.links, now.links);
    compare!(labels, Field::Labels, old.labels, new.labels);
    compare!(assignees, Field::Assignees, old.assignees, new.assignees);
    compare!(priority, Field::Priority, old.priority, new.priority);
    compare!(start_at, Field::Start, old.start_at, new.start_at);
    compare!(due_at, Field::Due, old.due_at, new.due_at);
    compare!(
        estimate_minutes,
        Field::Estimate,
        old.estimate_minutes,
        new.estimate_minutes
    );
    if both.is_empty() { Ok(next) } else { Err(both) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{id, summary};

    fn card() -> Card {
        Card {
            board: id("b"),
            summary: summary("a", "todo"),
            notes: "Bring nails".into(),
            checklist: vec![],
            github_links: vec![],
            links: vec![],
            files: vec![],
        }
    }

    #[test]
    fn a_change_goes_over_what_others_did_elsewhere_on_the_card() {
        let (base, mut now) = (card(), card());
        now.summary.revision = 4;
        now.summary.title = "Repair the roof".into();
        now.summary.due_at = Some(7);
        let mut change = UpdateCard::new(id("a"), 1);
        change.notes = Some("Bring nails and tar".into());
        // Clearing something is a change too.
        change.estimate_minutes = Some(None);
        change.start_at = Some(Some(3));
        let next = again(&change, &base, &now).unwrap();
        assert_eq!(next.revision, 4);
        assert_eq!(next.notes, change.notes);
        assert_eq!(next.start_at, Some(Some(3)));
        // The title and the due date of the other person stay.
        assert_eq!((&next.title, next.due_at), (&None, None));
        // It was empty already.
        assert_eq!(next.estimate_minutes, None);
    }

    #[test]
    fn the_same_field_has_to_be_decided() {
        let (base, mut now) = (card(), card());
        now.notes = "Bring screws".into();
        now.summary.title = "Roof".into();
        now.summary.due_at = Some(9);
        let mut change = UpdateCard::new(id("a"), 1);
        change.notes = Some("Bring tar".into());
        change.due_at = Some(None);
        change.title = Some("Roof".into());
        assert_eq!(
            again(&change, &base, &now).unwrap_err(),
            [Field::Notes, Field::Due]
        );
        // Both wrote the same title.
        now.notes.clone_from(&base.notes);
        now.summary.due_at = None;
        let next = again(&change, &base, &now).unwrap();
        assert_eq!((next.title, next.due_at), (None, None));
    }
}
