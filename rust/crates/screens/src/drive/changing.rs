//! What someone does with a file as a whole: its name, its place, who may use it, deleting it,
//! and its older versions. The server decides, and `aulora-drive` asks before others can read a
//! picture that says where it was taken.

use aulora_account::{Account, Do, Now};
use aulora_api::{
    Id,
    access::{Channel, Permission},
    files::{File, FilePlace, Person, Version},
    people as api,
};
use aulora_client_files::{
    history,
    rights::Rights,
    viewer::Viewer,
    words::{clean, size},
};
use aulora_drive::{Change, Take};
use aulora_people::{Choosing, Of, People, words};
use serde::{Deserialize, Serialize};

use super::{Act, Desk, LOADING, NOT_HERE, Pane, about, action, held, listing, name, open, who};
use crate::{
    Client, Numbers,
    asking::{Ask, Choice, Pick},
    chat::Hint,
    paper::Paper,
    people,
    pictures::What,
    rows::List,
    view::{Action, Button, Kind, Shape, View},
};

/// What to say once the copy without the place is there.
pub(super) const CLEANED: &str = "There are two files now: yours as it was, and a copy without the place, which \
    others can see.";
/// What the server takes, in bytes.
pub(super) const MOST_IN_NAME: usize = 255;

/// Where a text belongs that someone writes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Text {
    /// The name of this file.
    Name(Id),
}

/// What somebody waits for, by what is to happen after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Name,
    Delete,
    Restore,
    /// Fetching a copy of a Google document again.
    Refresh,
    /// Bringing it back, or another place, or other people.
    Other,
}

impl Doing {
    fn of(change: &Change) -> Self {
        match change {
            Change::Rename(_) => Self::Name,
            Change::Delete => Self::Delete,
            Change::Move(_) | Change::Share { .. } | Change::Undelete => Self::Other,
        }
    }

    /// What to say once it is done. Nothing if the screen shows it by itself.
    pub fn words(self) -> Option<&'static str> {
        match self {
            Self::Delete => Some("The file is deleted. You can bring it back for 30 days."),
            Self::Restore => Some("That version is the current one now."),
            Self::Refresh => Some("The copy is as new as the document now."),
            Self::Name | Self::Other => None,
        }
    }
}

fn may(file: &File, me: &Id, change: &Change) -> bool {
    change.allowed(file, me).is_ok()
}

/// The rows of a file's details that lead here.
pub(super) fn offer(account: &Account, file: &File, list: &mut List<'_>) {
    let (number, me, id) = (account.number, &account.kept.user, &file.id);
    if file.name.is_some() && may(file, me, &Change::Rename(String::new())) {
        let to = open(number, Pane::Name(id.clone()));
        list.tap("name", "Rename", "", to, "Open");
    }
    let share = Change::Share {
        seen: vec![],
        people: vec![],
    };
    if may(file, me, &share) {
        let to = open(number, Pane::Sharing(id.clone()));
        let detail = match file.people.len() {
            0 => "With nobody by name".to_owned(),
            1 => "With one person by name".to_owned(),
            others => format!("With {others} people by name"),
        };
        list.tap("share", "Share", detail, to, "Open");
    }
    if let Some(places) = places(account, file) {
        list.tap("move", "Move", "", places, "Choose a place");
    }
    let to = open(number, Pane::Versions(id.clone()));
    list.tap("versions", "Versions", "", to, "Open");
    if may(file, me, &Change::Delete) {
        let ask = Ask {
            title: format!("Delete {}?", name(file)),
            text: "Nobody can open it then. You can bring it back for 30 days.".to_owned(),
            word: "Delete".to_owned(),
            is_danger: true,
            then: action(number, Act::Delete(id.clone())),
        };
        let ask = Action::Ask(number, Box::new(ask));
        list.tap("delete", "Delete", "", ask, "Delete").is_danger = true;
    }
}

/// Whether this person may add files to a channel. The server asks for the same, and not whether
/// they have joined it.
pub(super) fn takes_files(channel: &Channel) -> bool {
    channel.permissions.has(Permission::AttachFiles) && !channel.archived
}

/// Every place that a file can be in, with its name: one's own, and then the channels.
pub(super) fn everywhere(account: &Account) -> Vec<(String, FilePlace)> {
    let channels = account.lists.channels();
    let channels = channels.filter(|own| !own.kind.is_direct() && takes_files(own));
    let mut channels: Vec<(String, FilePlace)> = channels
        .map(|own| (account.lists.title(own), FilePlace::Channel(own.id.clone())))
        .collect();
    channels.sort_by_key(|(title, _)| title.to_lowercase());
    let own = ("My files".to_owned(), FilePlace::Private);
    std::iter::once(own).chain(channels).collect()
}

/// Where the file can go. Nothing if there is no other place.
fn places(account: &Account, file: &File) -> Option<Action> {
    let (number, me) = (account.number, &account.kept.user);
    let all = everywhere(account).into_iter();
    let all = all.filter(|(_, place)| may(file, me, &Change::Move(place.clone())));
    let options = all.map(|(title, place)| {
        let is_here = place == file.place;
        let then = action(number, Act::Move(file.id.clone(), place));
        Choice::new(title, is_here, then)
    });
    let options: Vec<Choice> = options.collect();
    if options.iter().all(|option| option.is_chosen) {
        return None;
    }
    let pick = Pick {
        title: "Move to".to_owned(),
        text: Some("Everyone who sees a channel can read its files.".to_owned()),
        options,
    };
    Some(Action::Pick(number, Box::new(pick)))
}

/// Brings a deleted file back, after a question.
pub(super) fn undelete(account: &Account, file: &File) -> Option<Action> {
    if !may(file, &account.kept.user, &Change::Undelete) {
        return None;
    }
    let ask = Ask {
        title: format!("Bring back {}?", name(file)),
        text: "It goes where it was, and the same people can use it again.".to_owned(),
        word: "Bring back".to_owned(),
        is_danger: false,
        then: action(account.number, Act::Undelete(file.id.clone())),
    };
    Some(Action::Ask(account.number, Box::new(ask)))
}

pub(super) fn renaming(account: &Account, desk: &Desk, id: &Id) -> View {
    let paper = Paper::Drive(Text::Name(id.clone()));
    View {
        shape: Shape {
            title: "Rename".to_owned(),
            goes_back: true,
            paper: Some((account.number, paper)),
            ..Shape::default()
        },
        status: about::state(desk, id),
        busy: false,
        rows: vec![],
    }
}

/// What tells someone from others of the same name: what their account is called, if they go by
/// something else here, and their roles.
fn apart(account: &Account, person: &api::Person, now: i64) -> String {
    let own = person.name.as_deref().map(str::trim).unwrap_or_default();
    let is_other = !own.is_empty() && own != aulora_people::name(person).trim();
    let own = is_other.then(|| format!("Account name: {own}"));
    let standing = words::standing(person, account.lists.roles(), now);
    let parts = own.into_iter().chain([standing]);
    let parts: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
    parts.join(" · ")
}

/// Whoever has it by name first, and then others to choose from.
pub(super) fn sharing(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    people: &People,
    (id, now): (&Id, i64),
) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, format!("sharing {id}"));
    let file = desk.known(id);
    if let Some(file) = file {
        let shared = desk.people_of(file);
        let mut add = |user: &Id, called: &str, has: Option<bool>| {
            // Two can have the same name, and anyone can take another one's as a nickname.
            let who = people.person(user);
            let who = who.map(|own| apart(account, own, now)).unwrap_or_default();
            let way = |label: &str, edit: Option<bool>| {
                let then = Act::Share(id.clone(), user.clone(), edit);
                Choice::new(label, has == edit, action(number, then))
            };
            let pick = Pick {
                title: called.to_owned(),
                text: Some(who.clone()).filter(|who| !who.is_empty()),
                options: vec![
                    way("No access by name", None),
                    way("Can read", Some(false)),
                    way("Can edit", Some(true)),
                ],
            };
            let detail = match has {
                Some(true) => "Can edit",
                Some(false) => "Can read",
                None => "",
            };
            let detail = [detail, &who].into_iter().filter(|own| !own.is_empty());
            let detail = detail.collect::<Vec<_>>().join(" · ");
            let pick = Action::Pick(number, Box::new(pick));
            let key = format!("person {user}");
            let row = list.tap(&key, called, detail, pick, "Choose what they may do");
            row.face = Some(people::face(account, people, user, called));
        };
        for person in shared {
            let user = &person.user;
            let known = people.person(user).map(aulora_people::name);
            let called = known.unwrap_or_else(|| account.lists.called(user));
            add(user, called, Some(person.edit));
        }
        let found = people.listed(Of::Choice).groups;
        for person in found.iter().flat_map(|group| &group.people) {
            let user = &person.user;
            let has_it = shared.iter().any(|own| own.user == *user);
            if !has_it && *user != file.owner && Choosing::offers(person, &account.kept.user) {
                add(user, aulora_people::name(person), None);
            }
        }
        people::more(number, people, Of::Choice, &mut list);
    }
    let mut view = listing("Share", None, list);
    view.shape.fields = vec![Kind::Find];
    view.status = about::state(desk, id).or_else(|| people::choice_state(people));
    view
}

pub(super) fn versions(account: &Account, numbers: &mut Numbers, desk: &Desk, id: &Id) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, format!("versions {id}"));
    let sheet = desk.drive().file(id);
    let file = desk.known(id);
    let versions = sheet
        .and_then(|sheet| sheet.versions())
        .filter(|_| file.is_some());
    let head = file.map(|file| file.revision);
    for version in versions.into_iter().flat_map(|own| own.latest_first()) {
        let is_current = head == Some(version.revision);
        let by = who(account, &version.author);
        let title = if is_current {
            "Current version"
        } else {
            "Version"
        };
        let detail = format!("{by}, {}", described(version));
        let key = format!("version {}", version.revision);
        let row = list.row(&key, title, detail);
        row.at = Some(version.at);
        if !is_current {
            let to = Pane::Version(id.clone(), version.revision);
            row.tap = Some((open(number, to), "Open"));
        }
    }
    let is_empty = list.rows.is_empty();
    let mut view = listing("Versions", None, list);
    let waits = || {
        let words = if desk.drive().is_online() {
            LOADING
        } else {
            NOT_HERE
        };
        is_empty.then(|| words.to_owned())
    };
    view.status = about::state(desk, id).or_else(waits);
    view
}

fn described(version: &Version) -> String {
    if version.lost {
        "Its content was lost".to_owned()
    } else if version.kept {
        size(u64::try_from(version.size).unwrap_or_default())
    } else {
        "Not kept any more".to_owned()
    }
}

/// An older version, and what someone can do with it.
pub(super) fn version(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    (id, revision): (&Id, i64),
) -> View {
    let (number, user) = (account.number, &account.kept.user);
    let mut list = List::new(account, numbers, format!("version {id} {revision}"));
    let sheet = desk.drive().file(id);
    let file = desk.known(id);
    let own = sheet.and_then(|sheet| sheet.versions()?.get(revision));
    let mut status = about::state(desk, id);
    if let (Some(sheet), Some(file), Some(own)) = (sheet, file, own) {
        let detail = format!("{}, {}", who(account, &own.author), described(own));
        list.row("what", "", detail).at = Some(own.at);
        let rights = Rights { file, user };
        match history::read(own, rights) {
            Err(why) => {
                list.row("why", "", why.message());
            }
            Ok(()) => {
                let save = action(number, Act::SaveVersion(id.clone(), revision));
                list.tap("save", "Save a copy", "", save, "Save");
            }
        }
        if history::restore(own, rights).is_ok() {
            let ask = Ask {
                title: "Make this the current version?".to_owned(),
                text: "The version that is current now stays in the list.".to_owned(),
                word: "Make it current".to_owned(),
                is_danger: false,
                then: action(number, Act::Restore(id.clone(), revision)),
            };
            let ask = Action::Ask(number, Box::new(ask));
            list.tap("restore", "Make it the current version", "", ask, "Restore");
        }
        let reading = desk
            .old(id, revision)
            .filter(|_| history::read(own, rights).is_ok());
        if let Some(reading) = reading {
            held(number, id, reading, None, &mut list);
        }
        let is_read = matches!(
            sheet.shown().map(|shown| shown.viewer),
            Some(Viewer::Text(_) | Viewer::Grid | Viewer::Word | Viewer::Workbook | Viewer::Deck)
        );
        let waits = is_read && own.kept && sheet.content_of(revision).is_none();
        let problem = sheet.problem(revision).map(str::to_owned);
        let loading = waits.then(|| LOADING.to_owned());
        status = status.or(problem).or(loading);
    } else if status.is_none() {
        status = Some(LOADING.to_owned());
    }
    let mut view = listing("Older version", None, list);
    view.status = status;
    view
}

/// Before others can read a picture. Going back changes nothing.
pub(super) fn question(account: &Account, desk: &Desk, act: u64) -> View {
    let ask = desk.drive().asks(act);
    let mut buttons = vec![];
    let mut text = None;
    if let Some(ask) = ask {
        for (take, label) in ask.answers {
            let answer = action(account.number, Act::Answer(act, take));
            buttons.push(Button::other(answer, label));
        }
        if ask.answers.iter().all(|(take, _)| *take != Take::Leave) {
            buttons.push(Button::other(Action::Back, "Cancel"));
        }
        text = Some(ask.text);
    }
    View {
        shape: Shape {
            title: "Before others can see it".to_owned(),
            text,
            buttons,
            goes_back: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

impl Client {
    fn change_file(&mut self, account: u64, file: &Id, change: Change, now: Now) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let doing = Doing::of(&change);
        let accounts = &mut self.accounts;
        let outcome = desk.begin(accounts, file, doing, now, |drive, now| {
            drive.change(file, change, now)
        });
        self.take(outcome)
    }

    /// What this file is now, if someone may still see it.
    fn file_now(&self, account: u64, file: &Id) -> Option<&File> {
        self.sections.drive.of(account)?.known(file)
    }

    pub(super) fn change_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        match act {
            Act::Rename(file) => {
                let desk = self.sections.drive.of(account);
                let name = desk.map(|desk| desk.name_of(file)).unwrap_or_default();
                self.change_file(account, file, Change::Rename(name), now)
            }
            Act::Move(file, place) => {
                let is_there = self
                    .file_now(account, file)
                    .is_some_and(|own| own.place == *place);
                if is_there {
                    return vec![];
                }
                self.change_file(account, file, Change::Move(place.clone()), now)
            }
            Act::Share(file, user, edit) => {
                let Some(desk) = self.sections.drive.of(account) else {
                    return vec![];
                };
                let Some(known) = desk.known(file) else {
                    return vec![];
                };
                if desk.is_changing(file) {
                    // Each change names everybody, so the next one has to know of this one.
                    self.tell("The last change is still on its way. Try again in a moment.");
                    return vec![];
                }
                let known = desk.people_of(known).to_vec();
                let had = known.iter().find(|own| own.user == *user);
                if had.map(|own| own.edit) == *edit {
                    return vec![];
                }
                let others = known.iter().filter(|own| own.user != *user);
                let mut people: Vec<Person> = others.cloned().collect();
                people.extend(edit.map(|edit| Person {
                    user: user.clone(),
                    edit,
                }));
                self.with_desk(account, |desk, accounts| {
                    desk.share(accounts, file, (known, people), now)
                })
            }
            Act::Delete(file) => self.change_file(account, file, Change::Delete, now),
            Act::Undelete(file) => self.change_file(account, file, Change::Undelete, now),
            Act::Restore(file, revision) => {
                let Some(desk) = self.sections.drive.of_mut(account) else {
                    return vec![];
                };
                let accounts = &mut self.accounts;
                let outcome = desk.begin(accounts, file, Doing::Restore, now, |drive, now| {
                    drive.restore(file, *revision, now)
                });
                self.take(outcome)
            }
            Act::Answer(act, take) => {
                let own = *act;
                // Before the answer, so that nobody takes the closed screen for a no.
                if let Some(desk) = self.sections.drive.of_mut(account) {
                    desk.answered(own, Some(*take));
                }
                self.panes.cut_in(&account, |pane| {
                    matches!(pane, crate::Pane::Drive(Pane::Question(asked)) if *asked == own)
                });
                if *take == Take::Clean {
                    self.tell("Making a copy without the place…");
                }
                self.with_files(account, now, |drive, now| drive.answer(own, *take, now))
            }
            _ => vec![],
        }
    }

    pub(super) fn saving_version(&self, account: u64, id: &Id, revision: i64) -> Option<Hint> {
        let desk = self.sections.drive.of(account)?;
        let file = desk.known(id)?;
        let sheet = desk.drive().file(id)?;
        let version = sheet.versions()?.get(revision)?;
        Some(Hint::Save {
            account,
            file: What::Drive(id.clone(), revision),
            name: name(file),
            mime: super::mime(file.format),
            size: u64::try_from(version.size).unwrap_or_default(),
        })
    }
}

/// What the field has at first.
pub(super) fn known_name(file: &File) -> String {
    clean(file.name.as_deref().unwrap_or_default())
}
