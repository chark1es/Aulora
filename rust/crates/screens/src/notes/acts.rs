//! What a tap does, and the search.

use aulora_account::{Do, Now as Clock};
use aulora_api::{
    Id,
    notes::{
        ArchiveNote, CreateFolder, CreateNote, CreateTag, DeleteFolder, DeleteNote, DeleteTag,
        Folder, MoveFolder, RenameFolder,
    },
};
use aulora_client_chat::seen;
use aulora_client_notes::{Retag, Shelves, Which};
use aulora_notebook::{Act as Command, Against, Doing, Notebook, Now, Out, Page, words};

use super::{
    Act, Name, Pane, Seen, Sure,
    desks::{After, Began, Naming, is_note},
};
use crate::{Client, chat::Hint, rows::List, view::View};

fn is_folder(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Notes(Pane::Folder(_)))
}

fn is_target(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::Notes(Pane::Into(_)))
}

/// What comes of a name that someone is done with.
pub(super) enum Change {
    Unnamed,
    /// Somebody deleted it before someone began.
    Gone,
    /// It is that way already.
    Nothing,
    Send(Command),
    /// Somebody else has changed the same meanwhile. That in words, and the command that
    /// replaces it. Ask first.
    Contested(String, Command),
}

impl Naming {
    pub(super) fn change(&self, book: &Notebook) -> Change {
        let name = self.text.trim().to_owned();
        if name.is_empty() {
            return Change::Unnamed;
        }
        Change::Send(match &self.name {
            Name::Note(which) => {
                let (folder, tags) = match which {
                    Which::Folder(folder) => (Some(folder.clone()), vec![]),
                    Which::Tag(tag) => (None, vec![tag.clone()]),
                    Which::All | Which::Unfiled | Which::Archived => (None, vec![]),
                };
                CreateNote {
                    title: name,
                    body: String::new(),
                    folder,
                    tags,
                }
                .into()
            }
            Name::Folder(parent) => CreateFolder {
                name,
                parent: parent.clone(),
            }
            .into(),
            Name::Tag => CreateTag {
                name,
                color: self.color.clone(),
            }
            .into(),
            Name::Rename(_) | Name::EditTag(_) => {
                return match (&self.began, book.shelves()) {
                    (Began::Folder(seen), Some(all)) => rename(seen, name, all),
                    (Began::Tag(seen), Some(all)) => match all.retag(seen, &name, &self.color) {
                        Retag::Send(command) => Change::Send(command.into()),
                        Retag::Nothing => Change::Nothing,
                        Retag::Contested(now, command) => {
                            Change::Contested(words::retagged(&now), command.into())
                        }
                    },
                    _ => Change::Gone,
                };
            }
        })
    }
}

fn rename(seen: &Folder, name: String, all: &Shelves) -> Change {
    let since = all.folder_since(seen);
    if name == since.renamed.unwrap_or(&seen.name) {
        return Change::Nothing;
    }
    let command = RenameFolder {
        folder: seen.id.clone(),
        revision: since.revision,
        name,
    };
    match since.renamed {
        Some(other) => Change::Contested(words::renamed(other), command.into()),
        None => Change::Send(command.into()),
    }
}

impl Client {
    /// One screen of notes. Nothing if the account is gone.
    pub(crate) fn notes_view(
        &mut self,
        account: u64,
        pane: &Pane,
        notice: Option<String>,
    ) -> Option<View> {
        let own = self.accounts.account(account)?;
        let desk = self.sections.notes.get(account)?;
        let seen = Seen {
            account: own,
            desk,
            book: desk.book(),
            now: desk.clock(&self.accounts, self.now),
        };
        let list = List::new(own, &mut self.numbers, format!("{pane:?}"));
        let mut view = seen.view(list, pane);
        view.status = match (notice, view.status) {
            (Some(notice), Some(status)) => Some(format!("{notice} {status}")),
            (notice, status) => notice.or(status),
        };
        Some(view)
    }

    /// Keeps the notes in step with what is open. That can close something.
    pub(crate) fn follow_notes(&mut self, now: Clock) -> Vec<Do> {
        let mut out = vec![];
        for account in self.sections.notes.accounts() {
            loop {
                let panes = self.panes.open(&account).iter();
                let panes = panes.filter_map(|pane| match pane {
                    crate::Pane::Notes(pane) => Some(pane.clone()),
                    _ => None,
                });
                let panes = panes.collect();
                let accounts = &mut self.accounts;
                let outcome = self.sections.notes.follow(accounts, account, panes, now);
                match outcome {
                    Some(outcome) => out.extend(self.take(outcome)),
                    None => break,
                }
            }
        }
        out
    }

    fn with_notes(
        &mut self,
        account: u64,
        now: Clock,
        call: impl FnOnce(&mut Notebook, Now) -> Out,
    ) -> Vec<Do> {
        let accounts = &mut self.accounts;
        let outcome = self.sections.notes.with(accounts, account, now, call);
        self.take(outcome)
    }

    fn ask_notes(
        &mut self,
        account: u64,
        now: Clock,
        after: After,
        call: impl FnOnce(&mut Notebook, Now) -> (u64, Out),
    ) -> Vec<Do> {
        let accounts = &mut self.accounts;
        let outcome = self.sections.notes.act(accounts, account, now, after, call);
        self.take(outcome)
    }

    fn notes_top(&self, account: u64) -> Option<&Pane> {
        match self.panes.open(&account).last()? {
            crate::Pane::Notes(pane) => Some(pane),
            _ => None,
        }
    }

    /// Closes this if it is on top.
    fn close_notes(&mut self, account: u64, pane: &Pane) {
        if self.notes_top(account) == Some(pane) {
            self.panes.back_in(&account);
        }
    }

    /// A tap on something of the notes.
    pub(crate) fn notes_act(&mut self, account: u64, act: &Act, now: Clock) -> Vec<Do> {
        self.notice = None;
        // Whatever was open to choose from is done with.
        if let Some(Pane::Menu(_)) = self.notes_top(account) {
            self.panes.back_in(&account);
        }
        let open = crate::Pane::Notes;
        match act {
            Act::Open(pane) => {
                self.panes.push(account, open(pane.clone()));
                vec![]
            }
            Act::Write(note) => {
                let desk = self.sections.notes.get(account);
                let allowed = desk.map(|desk| {
                    let clock = desk.clock(&self.accounts, now);
                    desk.book().may(Doing::Edit, clock)
                });
                match allowed {
                    Some(Err(why)) => self.tell(&why),
                    Some(Ok(())) => {
                        self.panes.push(account, open(Pane::Write(note.clone())));
                    }
                    None => {}
                }
                vec![]
            }
            Act::Tick(note, tick) => {
                self.with_notes(account, now, |book, now| book.tick_box(note, *tick, now))
            }
            Act::File(note, folder) => {
                let folder = folder.clone();
                self.ask_notes(account, now, After::Close(is_folder), |book, now| {
                    book.file(note, folder, now)
                })
            }
            Act::Tag(note, tag, on) => self.ask_notes(account, now, After::Nothing, |book, now| {
                book.tag(note, tag, *on, now)
            }),
            Act::Sort(order) => {
                self.with_notes(account, now, |book, now| book.sort_by(*order, now))
            }
            Act::Archive(note, archived) => {
                let command = ArchiveNote {
                    note: note.clone(),
                    archived: *archived,
                };
                self.command(account, command, After::Nothing, now)
            }
            Act::MoveFolder(folder, revision, parent) => {
                let desk = self.sections.notes.get(account);
                // The second of two quick taps would only be a conflict.
                if desk.is_some_and(|desk| desk.is_closing()) {
                    return vec![];
                }
                let command = MoveFolder {
                    folder: folder.clone(),
                    revision: *revision,
                    parent: parent.clone(),
                };
                self.command(account, command, After::Close(is_target), now)
            }
            Act::Color(color) => {
                let desk = self.sections.notes.get_mut(account);
                if let Some(naming) = desk.and_then(|desk| desk.naming.as_mut()) {
                    naming.color.clone_from(color);
                }
                vec![]
            }
            Act::Make => self.finish_name(account, false, now),
            Act::UseMine => self.finish_name(account, true, now),
            Act::UseTheirs => {
                if let Some(Pane::Name(_)) = self.notes_top(account) {
                    self.panes.back_in(&account);
                }
                vec![]
            }
            Act::Done(note) => {
                self.close_notes(account, &Pane::Write(note.clone()));
                vec![]
            }
            Act::KeepMine(note) => {
                self.close_notes(account, &Pane::Conflict(note.clone()));
                self.with_notes(account, now, |book, now| book.keep_mine(note, now))
            }
            Act::AsNew(note) => {
                if let Some(desk) = self.sections.notes.get_mut(account) {
                    desk.moves = true;
                }
                self.with_notes(account, now, |book, now| book.as_new(note, now))
            }
            Act::Copy(note) => {
                let desk = self.sections.notes.get(account);
                let page = desk.and_then(|desk| desk.book().page(note));
                let text = page.map(|page| format!("{}\n\n{}", page.title(), page.body()));
                self.hints.extend(text.map(Hint::Copy));
                vec![]
            }
            Act::Turn(note, number) => {
                let Some(desk) = self.sections.notes.get_mut(account) else {
                    return vec![];
                };
                desk.against = match desk.against {
                    Against::Before => Against::Now,
                    Against::Now => Against::Before,
                };
                let against = desk.against;
                self.with_notes(account, now, |book, now| {
                    book.compare(note, *number, against, now)
                })
            }
            Act::More => self.with_notes(account, now, Notebook::look_further),
            Act::Again(note) => {
                self.with_notes(account, now, |book, now| book.look_again(note, now))
            }
            Act::Browse(address) => {
                self.open_address(address);
                vec![]
            }
            Act::Sure(sure) => self.sure(account, sure, now),
        }
    }

    fn command(
        &mut self,
        account: u64,
        command: impl Into<Command>,
        after: After,
        now: Clock,
    ) -> Vec<Do> {
        self.ask_notes(account, now, after, |book, now| book.act(command, now))
    }

    fn sure(&mut self, account: u64, sure: &Sure, now: Clock) -> Vec<Do> {
        match sure {
            Sure::DeleteNote(note, seen) => {
                let (note, revision) = (note.clone(), Some(*seen));
                self.command(
                    account,
                    DeleteNote { note, revision },
                    After::Close(is_note),
                    now,
                )
            }
            Sure::DeleteFolder(folder, seen) => {
                let (folder, revision) = (folder.clone(), Some(*seen));
                // Its list has nothing to show any more.
                self.close_notes(account, &Pane::List(Which::Folder(folder.clone())));
                self.command(
                    account,
                    DeleteFolder { folder, revision },
                    After::Nothing,
                    now,
                )
            }
            Sure::DeleteTag(tag, seen) => {
                let (tag, revision) = (tag.clone(), Some(*seen));
                self.close_notes(account, &Pane::List(Which::Tag(tag.clone())));
                self.command(account, DeleteTag { tag, revision }, After::Nothing, now)
            }
            Sure::Discard(note, seen) => {
                let out = self.with_notes(account, now, |book, now| book.discard(note, *seen, now));
                // There is still something to look at if they have written on since.
                if !self.note_is(account, note, Page::is_unsaved) {
                    self.panes.cut_in(&account, is_note);
                }
                out
            }
            Sure::TakeTheirs(note, seen) => {
                self.chose_text(account, note, *seen, now, Notebook::take_theirs)
            }
            Sure::KeepThis(note, seen) => {
                self.chose_text(account, note, *seen, now, Notebook::keep_this)
            }
            Sure::TakeEarlier(note, seen) => {
                self.chose_text(account, note, *seen, now, Notebook::take_earlier)
            }
            Sure::Restore(note, version, seen) => {
                self.ask_notes(account, now, After::Nothing, |book, now| {
                    let history = book.page(note).and_then(Page::history);
                    let version = history.and_then(|history| history.version(*version));
                    book.restore(note, version, *seen, now)
                })
            }
        }
    }

    fn note_is(&self, account: u64, note: &Id, is_so: impl FnOnce(&Page) -> bool) -> bool {
        let desk = self.sections.notes.get(account);
        desk.and_then(|desk| desk.book().page(note))
            .is_some_and(is_so)
    }

    /// Someone has chosen between two texts of a note. If either isn't any more what they `seen`,
    /// both still stand there.
    fn chose_text(
        &mut self,
        account: u64,
        note: &Id,
        seen: seen::Seen,
        now: Clock,
        does: fn(&mut Notebook, &Id, seen::Seen, Now) -> Out,
    ) -> Vec<Do> {
        let out = self.with_notes(account, now, |book, now| does(book, note, seen, now));
        if !self.note_is(account, note, Page::is_contested) {
            self.close_notes(account, &Pane::Conflict(note.clone()));
        }
        out
    }

    /// Someone is done with a name. `over` also replaces what somebody else changed meanwhile.
    fn finish_name(&mut self, account: u64, over: bool, now: Clock) -> Vec<Do> {
        let Some(desk) = self.sections.notes.get_mut(account) else {
            return vec![];
        };
        let clock = desk.clock(&self.accounts, now);
        let writes = desk.book().may(Doing::Edit, clock).is_ok();
        let naming = desk.naming.as_ref().filter(|naming| !naming.waits());
        let Some(change) = naming.map(|naming| naming.change(desk.book())) else {
            return vec![];
        };
        let Some(naming) = &mut desk.naming else {
            return vec![];
        };
        naming.problem = None;
        let command = match change {
            Change::Unnamed => {
                naming.problem = Some("Give it a name first.".into());
                return vec![];
            }
            Change::Gone => {
                naming.problem = Some("Someone has deleted this.".into());
                return vec![];
            }
            Change::Nothing => {
                let pane = Pane::Name(naming.name.clone());
                self.close_notes(account, &pane);
                return vec![];
            }
            // The screen asks about it.
            Change::Contested(..) if !over => return vec![],
            Change::Send(command) | Change::Contested(_, command) => command,
        };
        naming.sends(writes);
        let number = naming.number;
        self.hints.push(Hint::Tick);
        self.command(account, command, After::Named(number), now)
    }

    /// What is in the field of the search for notes. Nothing if that isn't open.
    pub(crate) fn searched_notes(&self) -> Option<&str> {
        let here = *self.panes.here()?;
        if self.notes_top(here) != Some(&Pane::Search) {
            return None;
        }
        Some(&self.sections.notes.get(here)?.search)
    }

    /// The field has these words now. The notebook waits for a pause by itself.
    pub(crate) fn search_notes(&mut self, account: u64, words: &str, now: Clock) -> Vec<Do> {
        let Some(desk) = self.sections.notes.get_mut(account) else {
            return vec![];
        };
        if desk.search == words {
            return vec![];
        }
        words.clone_into(&mut desk.search);
        let mut out = self.with_notes(account, now, |book, now| book.look_for(words, now));
        self.settled(&mut out, now);
        out
    }
}
