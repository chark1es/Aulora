//! An open card as a list: its text, what is set on it, the checklist, links, files, comments
//! and what happened.

use aulora_api::{
    Id,
    board::{Card, Comment, Link, LinkKind, MAX_FILES, Priority},
};
use aulora_boards::{NewComment, Sheet, Spot, StrayKey, github_name};
use aulora_client_board::Rights;
use aulora_client_chat::seen;
use aulora_client_clean::{REMOVE, SEND, WARNING};
use aulora_client_files::words::{clean, size};
use aulora_conversation::Going as Way;

use super::{
    Act, Ask, List, Pane, Pick, Seen, Source, Text, When,
    tile::UNREADABLE,
    words::{day, due, duration, priority, state},
};
use crate::prose;

fn joined(names: Vec<&str>, none: &str) -> String {
    if names.is_empty() {
        none.into()
    } else {
        names.join(", ")
    }
}

/// It may say where it was taken, so nothing of it leaves before someone has decided.
fn asks(list: &mut List<'_>, key: &str, name: String, file: u64) {
    list.row(key, name, WARNING);
    list.tap(&format!("{key} send"), SEND, "", Act::Anyway(file), SEND);
    list.tap(
        &format!("{key} remove"),
        REMOVE,
        "",
        Act::Stop(file),
        REMOVE,
    );
}

impl Seen<'_> {
    pub(super) fn may_edit(&self, card: &Id) -> bool {
        self.may_card(card, |rights, card| rights.edit(card))
    }

    /// All of an open card.
    pub(super) fn card_rows(&self, list: &mut List<'_>, sheet: &Sheet) {
        let Some(card) = sheet.card() else {
            return;
        };
        self.strays_of(list, &card.board, &card.summary.id);
        self.texts(list, sheet, card);
        self.details(list, card);
        self.checklist(list, sheet, card);
        self.links(list, card);
        self.files(list, sheet, card);
        self.comments(list, sheet, card);
        if !sheet.activity().is_empty() {
            list.heading("Activity");
        }
        for one in sheet.activity() {
            let body = one.body.as_deref().unwrap_or("did something");
            let title = format!("{} {body}", self.lists.called(&one.actor));
            list.row(&format!("activity {}", one.id), title, "").at = Some(one.at);
        }
        self.ends(list, card);
    }

    fn texts(&self, list: &mut List<'_>, sheet: &Sheet, card: &Card) {
        let id = &card.summary.id;
        let may = self.may_edit(id);
        let write = |spot| Act::Open(Pane::Write(Text::Card(id.clone(), spot)));
        let title = if card.summary.damaged {
            UNREADABLE
        } else {
            sheet.text(&Spot::Title)
        };
        let unsaved = |spot: &Spot| state(sheet.form(spot)).map(|(words, _)| words);
        let detail = unsaved(&Spot::Title).unwrap_or_default();
        if may {
            list.tap("title", title, detail, write(Spot::Title), "Edit");
        } else {
            list.row("title", title, detail);
        }
        list.heading("Description");
        if let Some(words) = unsaved(&Spot::Notes) {
            list.row("notes state", words, "");
        }
        let notes = sheet.text(&Spot::Notes);
        for (at, line) in prose::lines(notes).into_iter().enumerate() {
            let links = line.prose.links().len();
            let row = list.all.line(&format!("notes {at}"), line);
            // A box in a text is ticked where the text is written.
            row.tap = None;
            if links > 0 {
                let more = Pane::Links(id.clone(), at);
                row.more = Some(super::action(self.account, Act::Open(more)));
            }
        }
        if may {
            let words = if notes.trim().is_empty() {
                "Add a description"
            } else {
                "Edit the description"
            };
            list.tap("notes", words, "", write(Spot::Notes), "Edit");
        } else if notes.trim().is_empty() {
            list.row("notes", "No description", "");
        }
    }

    fn details(&self, list: &mut List<'_>, card: &Card) {
        let one = &card.summary;
        let may = self.may_edit(&one.id);
        list.heading("Details");
        let board = self.boards.board(&card.board).and_then(|open| open.board());
        let columns = board.map(|board| board.columns.as_slice());
        let mut columns = columns.unwrap_or_default().iter();
        let column = columns.find(|own| own.id == one.column);
        let labels = board.map(|board| board.labels.as_slice());
        let labels = labels.unwrap_or_default().iter();
        let labels = labels.filter(|own| one.labels.contains(&own.id));
        let people = one.assignees.iter().map(|user| self.lists.called(user));
        let may_move =
            !one.archived && self.may(&card.board, |rights: Rights<'_>| rights.arrange());
        let start = one.start_at.map(|at| day(at, self.now.server));
        let ends = one.due_at.map(|at| match due(at, self.now.server) {
            (words, true) if !one.archived => format!("{words}, overdue"),
            (words, _) => words,
        });
        let estimate = one.estimate_minutes.map(|minutes| minutes.round() as i64);
        let estimate = estimate.map(|minutes| duration(minutes * 60_000));
        let none = || "None".to_owned();
        for (key, name, value, pick, may) in [
            (
                "column",
                "Column",
                column.map_or_else(none, |column| column.name.clone()),
                Pick::Column,
                may_move,
            ),
            (
                "priority",
                "Priority",
                match one.priority {
                    Priority::None => none(),
                    set => priority(set).into(),
                },
                Pick::Priority,
                may,
            ),
            (
                "people",
                "People",
                joined(people.collect(), "Nobody"),
                Pick::People,
                may,
            ),
            (
                "labels",
                "Labels",
                joined(labels.map(|label| label.name.as_str()).collect(), "None"),
                Pick::Labels,
                may,
            ),
            (
                "start",
                "Start",
                start.unwrap_or_else(none),
                Pick::Day(When::Start),
                may,
            ),
            (
                "due",
                "Due",
                ends.unwrap_or_else(none),
                Pick::Day(When::Due),
                may,
            ),
            (
                "estimate",
                "Estimate",
                estimate.unwrap_or_else(none),
                Pick::Estimate,
                may,
            ),
        ] {
            if may {
                let act = Act::Open(Pane::Pick(one.id.clone(), pick));
                list.tap(key, name, value, act, "Change");
            } else {
                list.row(key, name, value);
            }
        }
        self.time(list, card);
    }

    fn time(&self, list: &mut List<'_>, card: &Card) {
        let one = &card.summary;
        let time = aulora_client_board::tracked_ms(&one.timer, self.now.server);
        let running = one.timer.running.as_ref();
        let detail = match running {
            Some(running) => format!(
                "{}, {} is on it now",
                duration(time),
                self.lists.called(&running.user)
            ),
            None if time > 0 => duration(time),
            None => "None".into(),
        };
        let may = self.may_card(&one.id, |rights, card| match running {
            Some(_) => rights.stop_timer(card),
            None => rights.start_timer(card),
        });
        if may {
            let starts = running.is_none();
            let words = if starts { "Start" } else { "Stop" };
            let act = Act::Timer(one.id.clone(), starts);
            list.tap("time", "Time spent", detail, act, words);
        } else {
            list.row("time", "Time spent", detail);
        }
    }

    fn checklist(&self, list: &mut List<'_>, sheet: &Sheet, card: &Card) {
        let id = &card.summary.id;
        let may = self.may_edit(id);
        if card.checklist.is_empty() && !may {
            return;
        }
        let done = card.checklist.iter().filter(|item| item.done).count();
        let all = card.checklist.len();
        list.heading(if all == 0 {
            "Checklist".into()
        } else {
            format!("Checklist, {done} of {all} done")
        });
        for item in &card.checklist {
            let key = format!("item {}", item.id);
            let spot = Spot::Item(item.id.clone());
            let unsaved = state(sheet.form(&spot)).map(|(words, _)| words);
            let (text, detail) = (sheet.text(&spot), unsaved.unwrap_or_default());
            let row = if may {
                let tick = Act::Tick(id.clone(), item.id.clone(), !item.done);
                let words = if item.done { "Untick" } else { "Tick" };
                let row = list.tap(&key, text, detail, tick, words);
                let more = Pane::Item(id.clone(), item.id.clone());
                row.more = Some(super::action(self.account, Act::Open(more)));
                row
            } else {
                list.row(&key, text, detail)
            };
            row.check = Some(item.done);
        }
        if may {
            let write = Pane::Write(Text::Card(id.clone(), Spot::NewItem));
            list.tap("new item", "Add a line", "", Act::Open(write), "Add");
        }
    }

    fn links(&self, list: &mut List<'_>, card: &Card) {
        let id = &card.summary.id;
        let may = self.may_edit(id);
        if card.links.is_empty() && card.github_links.is_empty() && !may {
            return;
        }
        list.heading("Links");
        for url in &card.github_links {
            let act = Act::Browse(url.clone());
            let row = list.tap(&format!("link {url}"), github_name(url), "", act, "Open");
            if may {
                let ask = Pane::Ask(Ask::Unlink(id.clone(), url.clone()));
                row.more = Some(super::action(self.account, Act::Open(ask)));
            }
        }
        for link in &card.links {
            let key = format!("link {:?} {}", link.kind, link.id);
            let (name, act) = self.leads(link);
            match act {
                Some(act) => list.tap(&key, name, "", act, "Open"),
                None => list.row(&key, name, "This version can’t open it here yet"),
            };
        }
        if may {
            let write = Pane::Write(Text::Link(id.clone()));
            let words = "Add a link to GitHub";
            list.tap("new link", words, "", Act::Open(write), "Add");
        }
    }

    /// What a link says, and what opens it. It has no title of its own, because not everyone
    /// may see what it leads to.
    fn leads(&self, link: &Link) -> (String, Option<Act>) {
        let channel = |id: &Id| {
            let found = self.lists.channel(id);
            found.map(|channel| self.lists.title(channel))
        };
        match (link.kind, &link.within) {
            (LinkKind::Channel, _) => match channel(&link.id) {
                Some(name) => (name, Some(Act::Channel(link.id.clone()))),
                None => ("A channel that you can’t see".into(), None),
            },
            (LinkKind::Message, Some(within)) => match channel(within) {
                Some(name) => {
                    let act = Act::Message(within.clone(), link.id.clone());
                    (format!("A message in {name}"), Some(act))
                }
                None => ("A message that you can’t see".into(), None),
            },
            (LinkKind::Message, None) => ("A message".into(), None),
            (LinkKind::Card, _) => {
                let act = Act::Open(Pane::Card(link.id.clone()));
                ("Another card".into(), Some(act))
            }
            (LinkKind::Meeting, _) => ("A meeting".into(), None),
            (LinkKind::Note, _) => ("A note".into(), None),
            (LinkKind::Drive, _) => ("A file in Drive".into(), None),
        }
    }

    fn files(&self, list: &mut List<'_>, sheet: &Sheet, card: &Card) {
        let id = &card.summary.id;
        let may = self.may_card(id, |rights, card| rights.attach(card));
        let coming = self.boards.uploads(id);
        let own: Vec<_> = self.coming.iter().filter(|own| own.card == *id).collect();
        if card.files.is_empty() && coming.is_empty() && own.is_empty() && !may {
            return;
        }
        let has_room = self.boards.file_places(id) > own.len();
        list.heading("Files");
        for file in &card.files {
            let key = format!("file {file}");
            let row = match sheet.file(file) {
                None => match sheet.file_problem() {
                    Some(why) => {
                        let act = Act::LookAgain(id.clone());
                        list.tap(&key, "A file couldn’t be loaded", why, act, "Try again")
                    }
                    None => list.row(&key, "Loading a file…", ""),
                },
                Some(None) => list.row(&key, "This file isn’t here any more.", ""),
                Some(Some(found)) => {
                    let name = clean(found.name.as_deref().unwrap_or_default());
                    let detail = format!(
                        "{}, {}",
                        size(found.size),
                        self.lists.called(&found.uploader)
                    );
                    let row = list.tap(&key, name, detail, Act::File(file.clone()), "Open");
                    row.at = Some(found.at);
                    row
                }
            };
            if may {
                let ask = Pane::Ask(Ask::Detach(id.clone(), file.clone()));
                row.more = Some(super::action(self.account, Act::Open(ask)));
            }
        }
        for file in own {
            let key = format!("coming {}", file.file);
            let name = clean(&file.name);
            let stop = Act::Stop(file.file);
            if file.asks.is_some() {
                asks(list, &key, name, file.file);
            } else if let Some(why) = &file.problem {
                list.tap(&key, name, why.as_str(), stop, REMOVE);
            } else {
                list.tap(&key, name, "Preparing", stop, "Stop");
            }
        }
        for file in coming {
            let key = format!("upload {}", file.file);
            let name = clean(&file.name);
            let detail = match &file.going {
                Way::Asks => {
                    asks(list, &key, name, file.file);
                    continue;
                }
                Way::Failed(why) => {
                    list.row(&key, name, why.as_str());
                    let (again, words) = (Act::Again(file.file), "Try again");
                    list.tap(&format!("{key} again"), words, "", again, words);
                    let stop = Act::Stop(file.file);
                    list.tap(&format!("{key} remove"), REMOVE, "", stop, REMOVE)
                        .is_danger = true;
                    continue;
                }
                Way::Sending { waits: true, .. } => "Waiting for a connection".into(),
                Way::Sending { done, all, .. } => {
                    let share = u128::from(*done) * 100 / u128::from((*all).max(1));
                    format!("Sending, {}%", share.min(99))
                }
                Way::Preparing | Way::There => "Sending".into(),
            };
            list.tap(&key, name, detail, Act::Stop(file.file), "Stop");
        }
        if may && !has_room {
            // Nobody should take a photo that the card then refuses.
            let words = format!("A card can have up to {MAX_FILES} files.");
            list.row("full", "This card is full", words);
        } else if may {
            for (key, words, source) in [
                ("new photo", "Add a photo", Source::Photos),
                ("new file", "Add a file", Source::Files),
            ] {
                list.tap(key, words, "", Act::AddFile(id.clone(), source), "Add");
            }
        }
    }

    fn comments(&self, list: &mut List<'_>, sheet: &Sheet, card: &Card) {
        let id = &card.summary.id;
        let may = self.may_card(id, |rights, card| rights.comment(card));
        if sheet.comments().is_empty() && sheet.coming().is_empty() && !may {
            return;
        }
        list.heading("Comments");
        if may {
            let draft = sheet.text(&Spot::Comment);
            let words = state(sheet.form(&Spot::Comment)).map(|(words, _)| words);
            let title = if draft.trim().is_empty() {
                "Write a comment"
            } else {
                draft
            };
            let write = Pane::Write(Text::Card(id.clone(), Spot::Comment));
            let detail = words.unwrap_or_default();
            list.tap("new comment", title, detail, Act::Open(write), "Write");
        }
        for one in sheet.coming() {
            self.coming(list, &card.board, one);
        }
        for one in sheet.comments() {
            self.comment(list, sheet, id, one);
        }
        if sheet.is_loading_older() {
            list.row("older", "Loading older comments…", "");
        } else if sheet.has_older() {
            let act = Act::Older(id.clone());
            list.tap("older", "Show older comments", "", act, "Show");
        }
    }

    /// A comment that the server doesn't have yet.
    fn coming(&self, list: &mut List<'_>, board: &Id, one: &NewComment) {
        let key = format!("new comment {}", one.number);
        let author = self.lists.called(self.me);
        let Some(why) = &one.problem else {
            let title = format!("{author}, not saved yet");
            list.row(&key, title, one.text.as_str());
            return;
        };
        let title = format!("{author}, not saved: {why}");
        list.row(&key, title, one.text.as_str());
        let ask = Ask::Drop(
            board.clone(),
            StrayKey::Mail(one.number),
            seen::Seen::of(&one.text),
        );
        let (again, leave) = (Act::Retry(one.number), Act::Open(Pane::Ask(ask)));
        let words = "Try again";
        list.tap(&format!("{key} again"), words, "", again, words);
        let words = "Throw it away";
        list.tap(&format!("{key} leave"), words, "", leave, words)
            .is_danger = true;
    }

    fn comment(&self, list: &mut List<'_>, sheet: &Sheet, card: &Id, one: &Comment) {
        let spot = Spot::EditComment(one.id.clone());
        let mut detail = match &one.body {
            Some(_) => sheet.text(&spot).to_owned(),
            None => "This comment can’t be opened.".into(),
        };
        if let Some((words, _)) = state(sheet.form(&spot)) {
            detail = format!("{detail}\n{words}");
        } else if one.updated_at > one.at {
            detail += "\nEdited";
        }
        let author = self.lists.called(&one.author);
        let may = self.may_card(card, |rights, card| rights.change_comment(one, card));
        let row = list.row(&format!("comment {}", one.id), author, detail);
        row.at = Some(one.at);
        if may {
            let more = Pane::Comment(card.clone(), one.id.clone());
            row.more = Some(super::action(self.account, Act::Open(more)));
        }
    }

    /// Putting the card away, and what can't be undone.
    fn ends(&self, list: &mut List<'_>, card: &Card) {
        let id = &card.summary.id;
        let may = self.may(&card.board, |rights| rights.arrange());
        let manages = self.may(&card.board, |rights| rights.manage());
        if may || manages {
            list.heading("This card");
        }
        if may {
            let archived = card.summary.archived;
            let words = if archived { "Restore" } else { "Archive" };
            list.tap(
                "archive",
                words,
                "",
                Act::Archive(id.clone(), !archived),
                words,
            );
        }
        if manages {
            let saw = self.boards.card_seen(id).unwrap_or_default();
            let ask = Pane::Ask(Ask::DeleteCard(id.clone(), saw));
            list.tap("delete", "Delete…", "", Act::Open(ask), "Delete")
                .is_danger = true;
        }
    }

    /// Everything that a long press on a card offers. It does what dragging does, and more.
    pub(super) fn choices(&self, list: &mut List<'_>, id: &Id) {
        let Some((open, board, card)) = self.find(id) else {
            return;
        };
        list.tap(
            "open",
            "Open",
            "",
            Act::Open(Pane::Card(id.clone())),
            "Open",
        );
        let arranges = self.may(&board.id, |rights| rights.arrange()) && !card.archived;
        if let Some(live) = open.live().filter(|_| arranges) {
            list.heading("Move to");
            for column in board.columns.iter().filter(|own| own.id != card.column) {
                let key = format!("to {}", column.id);
                if live.is_full(column, Some(id)) {
                    list.row(&key, column.name.as_str(), "Full");
                } else {
                    let act = Act::MoveTo(id.clone(), column.id.clone());
                    list.tap(&key, column.name.as_str(), "", act, "Move");
                }
            }
            list.heading("In this column");
            use aulora_client_board::Step;
            for (key, words, step) in [
                ("top", "To the top", Step::Top),
                ("up", "Up", Step::Up),
                ("down", "Down", Step::Down),
                ("bottom", "To the bottom", Step::Bottom),
            ] {
                if live.step(id, step).is_some() {
                    list.tap(key, words, "", Act::Step(id.clone(), step), "Move");
                }
            }
        }
        list.heading("Card");
        if self.may_edit(id) {
            let mine = card.assignees.contains(self.me);
            let on_board = !board.private || board.members.contains(self.me);
            if mine || on_board {
                let words = if mine { "Take me off" } else { "Assign to me" };
                let act = Act::Person(id.clone(), self.me.clone(), !mine);
                list.tap("me", words, "", act, "Change");
            }
        }
        let running = card.timer.running.is_some();
        if self.may_card(id, |rights, card| match running {
            true => rights.stop_timer(card),
            false => rights.start_timer(card),
        }) {
            let words = if running {
                "Stop the timer"
            } else {
                "Start the timer"
            };
            list.tap(
                "timer",
                words,
                "",
                Act::Timer(id.clone(), !running),
                "Change",
            );
        }
        let copy = Act::Copy(card.title.clone());
        list.tap("copy", "Copy the title", "", copy, "Copy");
        if self.may(&board.id, |rights| rights.arrange()) {
            let words = if card.archived { "Restore" } else { "Archive" };
            let act = Act::Archive(id.clone(), !card.archived);
            list.tap("archive", words, "", act, words);
        }
        if self.may(&board.id, |rights| rights.manage()) {
            let saw = self.boards.card_seen(id).unwrap_or_default();
            let ask = Pane::Ask(Ask::DeleteCard(id.clone(), saw));
            list.tap("delete", "Delete…", "", Act::Open(ask), "Delete")
                .is_danger = true;
        }
    }

    /// What someone can do with a line of the checklist, beyond ticking it. Returns what it says.
    pub(super) fn item(&self, list: &mut List<'_>, card: &Id, item: &str) -> Option<String> {
        let sheet = self.boards.card(card).and_then(|sheet| sheet.card());
        let items = sheet.map(|card| card.checklist.as_slice());
        let items = items.unwrap_or_default();
        let at = items.iter().position(|own| own.id == item)?;
        let text = items[at].text.clone();
        if !self.may_edit(card) {
            return Some(text);
        }
        let write = Text::Card(card.clone(), Spot::Item(item.into()));
        list.tap("edit", "Edit", "", Act::Open(Pane::Write(write)), "Edit");
        let before = |at: usize| items.get(at).map(|own| own.id.clone());
        let to = |before| Act::MoveItem(card.clone(), item.into(), before);
        if at > 0 {
            list.tap("up", "Move up", "", to(before(at - 1)), "Move");
        }
        if at + 1 < items.len() {
            list.tap("down", "Move down", "", to(before(at + 2)), "Move");
        }
        let remove = Act::RemoveItem(card.clone(), item.into(), text.clone());
        list.tap("remove", "Remove", "", remove, "Remove");
        Some(text)
    }

    /// The addresses in a piece of the description.
    pub(super) fn addresses(&self, list: &mut List<'_>, card: &Id, at: usize) {
        let sheet = self.boards.card(card);
        let notes = sheet.map(|sheet| sheet.text(&Spot::Notes));
        let lines = prose::lines(notes.unwrap_or_default());
        for url in lines
            .get(at)
            .map(|line| line.prose.links())
            .unwrap_or_default()
        {
            list.tap(url, url, "", Act::Browse(url.into()), "Open");
        }
    }

    /// What someone can do with a comment. Returns what it says.
    pub(super) fn comment_choices(
        &self,
        list: &mut List<'_>,
        card: &Id,
        comment: &Id,
    ) -> Option<String> {
        let sheet = self.boards.card(card)?;
        let one = sheet.comments().iter().find(|own| own.id == *comment)?;
        if let Some(body) = &one.body {
            list.tap("copy", "Copy text", "", Act::Copy(body.clone()), "Copy");
        }
        if self.may_card(card, |rights, card| rights.change_comment(one, card)) {
            if one.body.is_some() {
                let write = Text::Card(card.clone(), Spot::EditComment(comment.clone()));
                list.tap("edit", "Edit", "", Act::Open(Pane::Write(write)), "Edit");
            }
            let ask = Ask::DeleteComment(card.clone(), comment.clone(), one.revision);
            let ask = Pane::Ask(ask);
            list.tap("delete", "Delete…", "", Act::Open(ask), "Delete")
                .is_danger = true;
        }
        one.body.clone()
    }
}
