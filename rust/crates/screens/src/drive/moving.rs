//! What is on its way to Drive, as rows: how far each file is, and what someone can do about it.

use aulora_account::{Account, Do, Now};
use aulora_client_files::{
    rights::Rights,
    words::{clean, size},
};
use aulora_drive::{Going, Stage};

use super::{
    Act, Desk, Goes, Pane, Place, Way, action,
    adding::{self, MOST_AT_ONCE, State},
    changing::takes_files,
    listing, open,
};
use crate::{
    Client, Numbers,
    asking::{Choice, Pick},
    chat::Hint,
    files::{Fetched, Lost, Picked},
    rows::List,
    view::{Action, Button, Shape, View},
};

/// One file on its way, whoever has it now.
struct Line {
    number: u64,
    name: String,
    detail: String,
    /// It doesn't get there without this person.
    is_stuck: bool,
    is_paused: bool,
    can_pause: bool,
    can_retry: bool,
    /// Bytes that are there, and all of them.
    sent: (u64, u64),
}

fn share((done, all): (u64, u64)) -> u128 {
    // It is only complete when the server says so.
    (u128::from(done) * 100 / u128::from(all.max(1))).min(99)
}

fn coming(number: u64, item: &adding::Item) -> Line {
    let detail = match &item.state {
        State::Coming(fetched) => match fetched.done {
            Some(done) => format!("Preparing, {}%", done.min(99)),
            None => "Preparing".to_owned(),
        },
        State::Looking(_) | State::Cleaning(_) => "Preparing".to_owned(),
        State::Ready(..) => "Waiting for the others, or for your answer".to_owned(),
        State::Lost(why) => why.clone(),
    };
    Line {
        number,
        name: clean(&item.name),
        detail,
        is_stuck: matches!(item.state, State::Lost(_)),
        is_paused: false,
        can_pause: false,
        can_retry: false,
        sent: (0, 0),
    }
}

fn going(own: &Going, is_online: bool) -> Option<Line> {
    let sent = (own.sent, own.size);
    let part = format!("{}% of {}", share(sent), size(own.size));
    let detail = match &own.stage {
        Stage::Done(_) => return None,
        Stage::Waiting if !is_online => format!("Waiting for a connection, {part}"),
        Stage::Waiting => format!("Waiting, {part}"),
        Stage::Going => format!("Sending, {part}"),
        Stage::Paused => format!("Paused, {part}"),
        Stage::Saving => "Saving…".to_owned(),
        Stage::Failed(why) => why.clone(),
    };
    let is_stuck = matches!(own.stage, Stage::Failed(_));
    Some(Line {
        number: own.number,
        name: clean(&own.name),
        detail,
        is_stuck,
        is_paused: own.stage == Stage::Paused,
        can_pause: matches!(own.stage, Stage::Waiting | Stage::Going),
        can_retry: is_stuck,
        sent,
    })
}

fn lines(desk: &Desk) -> Vec<Line> {
    let drive = desk.drive();
    let first = desk.adding.items();
    let first = first.map(|(number, item)| coming(number, item));
    let uploads = drive.uploads();
    let uploads = uploads.iter();
    let uploads = uploads.filter_map(|own| going(own, drive.is_online()));
    first.chain(uploads).collect()
}

/// One row for everything that is on its way.
pub(super) fn offer(account: &Account, desk: &Desk, list: &mut List<'_>) {
    let all = lines(desk);
    if all.is_empty() {
        return;
    }
    let title = match &all[..] {
        [only] => format!("Adding {}", only.name),
        all => format!("Adding {} files", all.len()),
    };
    let stuck = all.iter().filter(|line| line.is_stuck).count();
    let detail = match (stuck, &all[..]) {
        (_, [only]) => only.detail.clone(),
        (0, all) => {
            let sum = |of: fn(&Line) -> u64| all.iter().map(of).sum::<u64>();
            let sent = (sum(|line| line.sent.0), sum(|line| line.sent.1));
            format!("{}% of {}", share(sent), size(sent.1))
        }
        (1, _) => "One needs you".to_owned(),
        (many, _) => format!("{many} need you"),
    };
    list.tap(
        "moving",
        title,
        detail,
        open(account.number, Pane::Moving),
        "Show",
    );
}

pub(super) fn view(account: &Account, numbers: &mut Numbers, desk: &Desk) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, "moving".into());
    for line in lines(desk) {
        let key = format!("file {}", line.number);
        let to = open(number, Pane::Transfer(line.number));
        list.tap(&key, line.name, line.detail, to, "Show what you can do");
    }
    let is_empty = list.rows.is_empty();
    let mut view = listing("On their way", None, list);
    view.status = is_empty.then(|| "Everything is there.".to_owned());
    view
}

pub(super) fn one(account: &Account, numbers: &mut Numbers, desk: &Desk, of: u64) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, format!("transfer {of}"));
    let line = lines(desk).into_iter().find(|line| line.number == of);
    let title = line.as_ref().map(|line| line.name.clone());
    if let Some(line) = &line {
        list.row("state", "", line.detail.clone());
        let mut offer = |key: &str, words: &'static str, act: Act| {
            list.tap(key, words, "", action(number, act), words);
        };
        if line.can_retry {
            offer("again", "Try again", Act::UploadAgain(of));
        }
        if line.is_paused {
            offer("go on", "Go on", Act::Pause(of, false));
        }
        if line.can_pause {
            offer("pause", "Pause", Act::Pause(of, true));
        }
        offer("remove", "Don’t add it", Act::Cancel(of));
    }
    let mut view = listing(title.unwrap_or_else(|| "File".to_owned()), None, list);
    let over = || "This file isn’t on its way any more.".to_owned();
    view.status = line.is_none().then(over);
    view
}

/// Before others can read what someone adds. Going back adds nothing.
pub(super) fn question(account: &Account, desk: &Desk, group: u64) -> View {
    let ask = desk.adding.asks(group);
    let mut buttons = vec![];
    if let Some(ask) = &ask {
        for (take, label) in ask.answers {
            let answer = action(account.number, Act::Tell(group, take));
            buttons.push(Button::other(answer, label));
        }
        buttons.push(Button::other(Action::Back, "Add nothing"));
    }
    // Each question has a title of its own, so that a phone takes the next one for another.
    let name = ask.as_ref().and_then(|ask| ask.name.as_deref());
    let title = match name {
        Some(name) => format!("Before others can see {}", clean(name)),
        None => "Before others can see it".to_owned(),
    };
    let text = ask.map(|ask| ask.text);
    View {
        shape: Shape {
            title,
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

/// Where something new goes that someone adds on this screen.
pub(super) fn add_button(account: &Account, place: &Place) -> Option<Button> {
    if let Place::Channel(id) = place {
        account.lists.channel(id).filter(|own| takes_files(own))?;
    }
    let goes = Goes::New(place.takes()?);
    let add = action(account.number, Act::Add(goes));
    Some(Button::other(add, "Add"))
}

/// The row of a file's details for its next version.
pub(super) fn offer_version(
    account: &Account,
    file: &aulora_api::files::File,
    list: &mut List<'_>,
) {
    let user = &account.kept.user;
    if (Rights { file, user }).save().is_ok() {
        let goes = Goes::Version(file.id.clone(), file.revision);
        let add = action(account.number, Act::Add(goes));
        list.tap("replace", "Add a new version", "", add, "Choose a file");
    }
}

impl Client {
    pub(super) fn moving_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        match act {
            Act::Add(goes) if self.is_iphone => {
                let ways = [
                    ("Photos", Way::Photos),
                    ("Camera", Way::Camera),
                    ("Files", Way::Documents),
                ];
                let options = ways.map(|(label, from)| {
                    let then = action(account, Act::AddFrom(goes.clone(), from));
                    Choice::new(label, false, then)
                });
                let pick = Pick {
                    title: "Add from".to_owned(),
                    text: None,
                    options: options.into(),
                };
                self.panes.push(account, crate::Pane::Pick(Box::new(pick)));
                vec![]
            }
            Act::Add(goes) => self.pick_files(account, goes, Way::Any, now),
            Act::AddFrom(goes, from) => self.pick_files(account, goes, *from, now),
            Act::Tell(group, take) => self.with_desk(account, |desk, accounts| {
                desk.tell(accounts, (*group, Some(*take)), now)
            }),
            Act::Pause(file, paused) => {
                self.with_files(account, now, |drive, now| drive.pause(*file, *paused, now))
            }
            Act::UploadAgain(file) => self.with_files(account, now, |drive, now| {
                drive.upload_again(*file, None, now)
            }),
            Act::Cancel(file) => {
                let own = *file;
                self.panes.cut_in(
                    &account,
                    |pane| matches!(pane, crate::Pane::Drive(Pane::Transfer(of)) if *of == own),
                );
                self.with_desk(account, |desk, accounts| desk.give_up(accounts, own, now))
            }
            _ => vec![],
        }
    }

    fn pick_files(&mut self, account: u64, goes: &Goes, from: Way, now: Now) -> Vec<Do> {
        self.hints.push(Hint::Files(account, goes.clone(), from));
        // The server says how large a file can be, while someone chooses.
        self.choosing(account, now)
    }

    // What an app says about files that someone adds.

    /// Someone picked a file for Drive, after [`Hint::Files`]. As with
    /// [`attach`](Self::attach), the app makes a copy then, and calls
    /// [`picked`](Self::picked) or [`lost`](Self::lost) with this number. Nothing if no more
    /// can go there. If there are too many at once, that is said.
    pub fn add_file(&mut self, account: u64, goes: &Goes, name: String) -> Option<u64> {
        if self.is_leaving(account) {
            return None;
        }
        let desk = self.sections.drive.of_mut(account)?;
        if desk.adding.is_full() {
            self.tell(&format!(
                "You can add {MOST_AT_ONCE} files at once. Add the others once these are there."
            ));
            return None;
        }
        desk.adding.add(goes, name)
    }

    /// Whether so many files that someone picked together can go there. If they can't, that is
    /// said, and none of them may be added: nobody could tell which one they meant.
    pub fn takes_together(&mut self, goes: &Goes, count: usize) -> bool {
        let takes = count <= 1 || !matches!(goes, Goes::Version(..));
        if !takes {
            self.tell("Choose only one file for the new version. Nothing was added.");
        }
        takes
    }

    pub(crate) fn fetching_for_drive(&mut self, account: u64, file: u64, fetched: Fetched) {
        if let Some(desk) = self.sections.drive.of_mut(account) {
            desk.adding.fetching(file, fetched);
        }
    }

    pub(crate) fn picked_for_drive(
        &mut self,
        account: u64,
        file: u64,
        picked: Picked,
        now: Now,
    ) -> Vec<Do> {
        let mut out = self.with_desk(account, |desk, accounts| {
            desk.picked(accounts, file, picked, now)
        });
        self.settled(&mut out, now);
        out
    }

    pub(crate) fn lost_for_drive(
        &mut self,
        account: u64,
        file: u64,
        lost: Lost,
        now: Now,
    ) -> Vec<Do> {
        let why = lost.why(self.largest(account));
        let mut out = self.with_desk(account, |desk, accounts| {
            desk.lost(accounts, file, why, now)
        });
        self.settled(&mut out, now);
        out
    }

    /// What came of a [`Chore::Copy`](crate::files::Chore::Copy).
    pub fn copied(&mut self, account: u64, what: super::Copied, now: Now) -> Vec<Do> {
        let mut out = self.with_desk(account, |desk, accounts| desk.copied(accounts, what, now));
        self.settled(&mut out, now);
        out
    }
}
