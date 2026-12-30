//! Changes of a board itself. Like those of a card they say what someone wants, and not what
//! the board then looks like, so that two people can change it at the same time.

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    board::{Board, Column, Label, ShareBoard, UpdateBoard},
};
use aulora_client_board::{Writing, reordered};

use crate::Act;

/// For new labels, one after the other. All can be told apart, also by most who see fewer
/// colors.
pub const COLORS: [&str; 8] = [
    "#c2410c", "#1d4ed8", "#15803d", "#a16207", "#7e22ce", "#be185d", "#0e7490", "#4b5563",
];

/// What someone does to a board.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Name(Writing),
    Description(Writing),
    AddColumn {
        id: String,
        name: String,
    },
    RenameColumn {
        id: String,
        name: Writing,
    },
    /// How many cards it takes at most. Nothing for any number.
    Limit {
        id: String,
        limit: Option<u32>,
    },
    /// In front of another one, or to the end.
    MoveColumn {
        id: String,
        before: Option<String>,
    },
    /// Not while it has cards, archived ones too.
    RemoveColumn {
        id: String,
        /// What it was called when the person chose this, in a menu that they can have opened long
        /// before.
        name: String,
    },
    /// Without a color it gets one that no other label has.
    AddLabel {
        id: String,
        name: String,
        color: Option<String>,
    },
    RenameLabel {
        id: String,
        name: Writing,
    },
    /// `#rrggbb`.
    ColorLabel {
        id: String,
        color: String,
    },
    /// Not while a card has it.
    RemoveLabel {
        id: String,
        /// As with a column.
        name: String,
    },
    /// Who can see it: whether it is private, and who joins or leaves its members. Say what it
    /// is for the first if only people change.
    Share {
        private: bool,
        people: BTreeMap<Id, bool>,
    },
}

/// What to do about a [`Setting`] now.
#[derive(Debug, PartialEq)]
pub(crate) enum Next {
    Send(Box<Act>),
    /// It is that way already.
    Nothing,
    /// Somebody else changed the same thing, or it is gone.
    Contested,
}

/// For what one picks: it has to be as it was seen, unless it is that way already.
fn pick<T: Clone + PartialEq>(place: &mut T, seen: Option<&T>, wanted: &T) -> Result<(), ()> {
    if *place != *wanted && seen.is_some_and(|seen| *seen != *place) {
        return Err(());
    }
    place.clone_from(wanted);
    Ok(())
}

/// The list after a change of one of its parts. `Err` if that is gone, or somebody else has
/// changed it.
fn changed<T: Clone>(
    list: &[T],
    is_it: impl Fn(&T) -> bool,
    change: impl FnOnce(&mut T) -> Result<(), ()>,
) -> Result<Vec<T>, ()> {
    let mut next = list.to_vec();
    change(next.iter_mut().find(|one| is_it(one)).ok_or(())?)?;
    Ok(next)
}

fn write(place: &mut String, writing: &Writing) -> Result<(), ()> {
    if writing.is_contested(place) {
        return Err(());
    }
    place.clone_from(&writing.text);
    Ok(())
}

/// The first color that no label has yet, or else one that is used least.
fn color(labels: &[Label]) -> String {
    let used = |color: &&&str| {
        let same = |label: &&Label| label.color.eq_ignore_ascii_case(color);
        labels.iter().filter(same).count()
    };
    let first = COLORS.iter().min_by_key(used);
    first.copied().unwrap_or_default().to_owned()
}

impl Setting {
    /// What to do about it over the board as it is now. `seen` is the one that the person was
    /// looking at.
    pub(crate) fn over(&self, seen: &Board, board: &Board) -> Next {
        let mut next = UpdateBoard {
            board: board.id.clone(),
            revision: board.revision,
            name: None,
            description: None,
            columns: None,
            labels: None,
        };
        let columns = &board.columns;
        let labels = &board.labels;
        let seen_column = |id: &str| seen.columns.iter().find(|own| own.id == id);
        let seen_label = |id: &str| seen.labels.iter().find(|own| own.id == id);
        let column = |id: &str, change: &dyn Fn(&mut Column) -> Result<(), ()>| {
            changed(columns, |own| own.id == id, change).map(Some)
        };
        let label = |id: &str, change: &dyn Fn(&mut Label) -> Result<(), ()>| {
            changed(labels, |own| own.id == id, change).map(Some)
        };
        let done = match self {
            Self::Name(writing) => {
                let mut name = board.name.clone();
                write(&mut name, writing).map(|()| next.name = Some(name))
            }
            Self::Description(writing) => {
                let mut text = board.description.clone();
                write(&mut text, writing).map(|()| next.description = Some(text))
            }
            Self::AddColumn { id, name } => {
                let mut all = columns.clone();
                if all.iter().all(|own| own.id != *id) {
                    all.push(Column {
                        id: id.clone(),
                        name: name.clone(),
                        wip_limit: None,
                    });
                }
                next.columns = Some(all);
                Ok(())
            }
            Self::RenameColumn { id, name } => {
                column(id, &|own| write(&mut own.name, name)).map(|all| next.columns = all)
            }
            Self::Limit { id, limit } => column(id, &|own| {
                let was = seen_column(id).map(|seen| &seen.wip_limit);
                pick(&mut own.wip_limit, was, limit)
            })
            .map(|all| next.columns = all),
            Self::MoveColumn { id, before } => {
                next.columns = reordered(columns, id, before.as_deref());
                Ok(())
            }
            // Whoever removes one means what it was called.
            Self::RemoveColumn { id, name }
                if columns.iter().any(|own| own.id == *id && own.name != *name) =>
            {
                Err(())
            }
            Self::RemoveColumn { id, .. } => {
                let mut all = columns.clone();
                all.retain(|own| own.id != *id);
                next.columns = Some(all);
                Ok(())
            }
            Self::AddLabel {
                id,
                name,
                color: wanted,
            } => {
                let mut all = labels.clone();
                if all.iter().all(|own| own.id != *id) {
                    all.push(Label {
                        id: id.clone(),
                        name: name.clone(),
                        color: wanted.clone().unwrap_or_else(|| color(labels)),
                    });
                }
                next.labels = Some(all);
                Ok(())
            }
            Self::RenameLabel { id, name } => {
                label(id, &|own| write(&mut own.name, name)).map(|all| next.labels = all)
            }
            Self::ColorLabel { id, color } => label(id, &|own| {
                let was = seen_label(id).map(|seen| &seen.color);
                pick(&mut own.color, was, color)
            })
            .map(|all| next.labels = all),
            Self::RemoveLabel { id, name }
                if labels.iter().any(|own| own.id == *id && own.name != *name) =>
            {
                Err(())
            }
            Self::RemoveLabel { id, .. } => {
                let mut all = labels.clone();
                all.retain(|own| own.id != *id);
                next.labels = Some(all);
                Ok(())
            }
            // Members are chosen for a private board. On one that everyone may see now, they
            // would mean something else, and nobody hides it by choosing them.
            Self::Share { private, people }
                if !people.is_empty()
                    && *private == seen.private
                    && seen.private != board.private =>
            {
                Err(())
            }
            Self::Share { private, people } => {
                let mut members = board.members.clone();
                members.retain(|member| people.get(member) != Some(&false));
                for (person, joins) in people {
                    if *joins && !members.contains(person) {
                        members.push(person.clone());
                    }
                }
                if *private == board.private && members == board.members {
                    return Next::Nothing;
                }
                return Next::Send(Box::new(Act::ShareBoard(ShareBoard {
                    board: board.id.clone(),
                    revision: board.revision,
                    private: *private,
                    members,
                })));
            }
        };
        if done.is_err() {
            return Next::Contested;
        }
        // What stays as it is isn't sent.
        next.name = next.name.filter(|name| *name != board.name);
        next.description = next.description.filter(|text| *text != board.description);
        next.columns = next.columns.filter(|all| all != columns);
        next.labels = next.labels.filter(|all| all != labels);
        let nothing = next.name.is_none()
            && next.description.is_none()
            && next.columns.is_none()
            && next.labels.is_none();
        if nothing {
            Next::Nothing
        } else {
            Next::Send(Box::new(Act::UpdateBoard(next)))
        }
    }

    /// The board once the server has carried this out. It has the old revision.
    pub(crate) fn after(&self, board: Board) -> Board {
        let Next::Send(act) = self.over(&board, &board) else {
            return board;
        };
        match *act {
            Act::UpdateBoard(change) => Board {
                name: change.name.unwrap_or(board.name),
                description: change.description.unwrap_or(board.description),
                columns: change.columns.unwrap_or(board.columns),
                labels: change.labels.unwrap_or(board.labels),
                ..board
            },
            Act::ShareBoard(change) => Board {
                private: change.private,
                members: change.members,
                ..board
            },
            _ => board,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{board, id};

    fn sent(setting: &Setting, over: &Board) -> UpdateBoard {
        match setting.over(over, over) {
            Next::Send(act) => match *act {
                Act::UpdateBoard(change) => change,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    fn writing(base: &str, text: &str) -> Writing {
        Writing {
            base: base.into(),
            text: text.into(),
        }
    }

    #[test]
    fn a_change_leaves_alone_what_somebody_else_changed() {
        let mut now = board();
        now.name = "Their name".into();
        now.columns[0].name = "Their column".into();
        now.revision = 7;
        let id = now.columns[1].id.clone();
        let base = now.columns[1].name.clone();
        let rename = Setting::RenameColumn {
            id,
            name: writing(&base, "Mine"),
        };
        let change = sent(&rename, &now);
        assert_eq!((change.revision, change.name.clone()), (7, None));
        let columns = change.columns.unwrap();
        assert_eq!(columns[0].name, "Their column");
        assert_eq!(columns[1].name, "Mine");
    }

    #[test]
    fn the_same_text_or_one_that_is_gone_is_contested() {
        let mut now = board();
        now.name = "Theirs".into();
        let name = Setting::Name(writing("Trail", "Mine"));
        assert_eq!(name.over(&now, &now), Next::Contested);
        let gone = Setting::Limit {
            id: "x".into(),
            limit: Some(2),
        };
        assert_eq!(gone.over(&now, &now), Next::Contested);
        // Twice the same is no change.
        let same = Setting::Name(writing("Trail", "Theirs"));
        assert_eq!(same.over(&now, &now), Next::Nothing);
        let gone = Setting::RemoveColumn {
            id: "x".into(),
            name: "x".into(),
        };
        assert_eq!(gone.over(&now, &now), Next::Nothing);
    }

    #[test]
    fn sharing_adds_and_removes_and_forgets_nobody() {
        let mut now = board();
        now.private = true;
        now.members = vec![id("mira"), id("noor"), id("tam")];
        let people = [(id("noor"), false), (id("jun"), true)].into();
        let share = Setting::Share {
            private: true,
            people,
        };
        let Next::Send(act) = share.over(&now, &now) else {
            panic!();
        };
        let Act::ShareBoard(change) = *act else {
            panic!();
        };
        assert_eq!(change.members, [id("mira"), id("tam"), id("jun")]);
        now.members = change.members;
        assert_eq!(share.over(&now, &now), Next::Nothing);
        // Somebody else has opened it to everyone meanwhile. Choosing people doesn't hide it.
        let mut open = now.clone();
        open.private = false;
        let people = [(id("theo"), true)].into();
        let share = Setting::Share {
            private: true,
            people,
        };
        assert_eq!(share.over(&now, &open), Next::Contested);
        assert!(share.after(now).members.contains(&id("theo")));
    }

    #[test]
    fn what_somebody_else_has_just_picked_is_never_replaced_unseen() {
        let (seen, mut now) = (board(), board());
        now.columns[0].wip_limit = Some(5);
        now.columns[1].name = "Their column".into();
        now.labels[0].color = COLORS[5].into();
        let limit = |limit| Setting::Limit {
            id: "todo".into(),
            limit,
        };
        let color = |color: &str| Setting::ColorLabel {
            id: "wood".into(),
            color: color.into(),
        };
        let old = |list: &[Column]| list[1].name.clone();
        let remove = |name: String| Setting::RemoveColumn {
            id: "doing".into(),
            name,
        };
        // Also if the new name was here already when they chose, in a menu with the old one.
        let late = remove(old(&seen.columns));
        assert_eq!(late.over(&now, &now), Next::Contested);
        let remove = remove(old(&now.columns));
        assert!(matches!(remove.over(&seen, &now), Next::Send(_)));
        for setting in [limit(Some(3)), color(COLORS[0])] {
            assert_eq!(setting.over(&seen, &now), Next::Contested, "{setting:?}");
            // Whoever has seen it means it.
            assert!(matches!(setting.over(&now, &now), Next::Send(_)));
        }
        // Both picked the same.
        assert_eq!(limit(Some(5)).over(&seen, &now), Next::Nothing);
        assert_eq!(color(COLORS[5]).over(&seen, &now), Next::Nothing);
        // One's own change before it was seen too.
        let seen = limit(Some(5)).after(seen);
        let change = limit(Some(3)).over(&seen, &now);
        assert!(matches!(change, Next::Send(_)));
        // Once it is carried out, the column with the name that they saw is gone.
        let left = remove.after(now).columns;
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn new_labels_get_different_colors() {
        let mut now = board();
        now.labels.clear();
        for at in 0..9 {
            let add = Setting::AddLabel {
                id: format!("l{at}"),
                name: "Trail".into(),
                color: None,
            };
            now.labels = sent(&add, &now).labels.unwrap();
        }
        let colors: Vec<&str> = now.labels.iter().map(|own| own.color.as_str()).collect();
        assert_eq!(colors[..8], COLORS);
        assert_eq!(colors[8], COLORS[0]);
    }
}
