//! What someone does with notes, folders and tags, and what comes of it.

use aulora_api::{
    Code, Failure, Id,
    notes::{GetNote, Note, NoteSummary, UpdateNote},
};
use aulora_client_notes::{Rights, Text};
use serde_json::Value;

use crate::{Act, Notebook, Now, Out, Page, Say, notebook::Asked, pages::TRIES, words};

/// What someone wants to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    /// Make notes and folders.
    Create,
    /// Change and archive notes, folders and tags, and make tags.
    Edit,
    Delete,
}

impl Act {
    pub fn doing(&self) -> Doing {
        match self {
            Self::CreateFolder(_) | Self::CreateNote(_) => Doing::Create,
            Self::ArchiveNote(_)
            | Self::CreateTag(_)
            | Self::MoveFolder(_)
            | Self::RenameFolder(_)
            | Self::UpdateNote(_)
            | Self::UpdateTag(_) => Doing::Edit,
            Self::DeleteFolder(_) | Self::DeleteNote(_) | Self::DeleteTag(_) => Doing::Delete,
        }
    }
}

/// A change that the server hasn't answered yet.
#[derive(Debug)]
pub(crate) enum Acting {
    /// True for a new note.
    Plain(bool),
    /// A new note of what someone wrote in this one.
    New(Id, Text),
    /// What someone wrote in a note.
    Save(Id),
    Change(Change),
}

/// A change of one thing about a note, which goes on over whatever others change.
#[derive(Clone, Debug)]
pub(crate) struct Change {
    pub note: Id,
    pub what: What,
    /// How often others were faster.
    pub tries: u32,
}

#[derive(Clone, Debug)]
pub(crate) enum What {
    File(Option<Id>),
    Tag(Id, bool),
    /// An earlier title and text. It goes over nothing but what the person has seen.
    Text(String, String),
}

impl Change {
    /// Nothing if the note is that way already.
    fn over(&self, now: &NoteSummary) -> Option<UpdateNote> {
        let mut command = UpdateNote::new(self.note.clone(), now.revision);
        match &self.what {
            What::File(folder) if *folder == now.folder => return None,
            What::File(folder) => command.folder = Some(folder.clone()),
            What::Tag(tag, on) if now.tags.contains(tag) == *on => return None,
            What::Tag(tag, on) => {
                let mut tags = now.tags.clone();
                tags.retain(|own| own != tag);
                tags.extend(on.then(|| tag.clone()));
                command.tags = Some(tags);
            }
            What::Text(title, body) => {
                command.title = Some(title.clone());
                command.body = Some(body.clone());
            }
        }
        Some(command)
    }
}

impl Notebook {
    /// Whether this person may do it, or why not. Show what they can't do with the reason.
    /// Without a connection only writing works; see [`Notebook::now_may`].
    pub fn may(&self, doing: Doing, now: Now) -> Result<(), String> {
        let Some(me) = &self.rights else {
            return Err(words::UNKNOWN.into());
        };
        let rights = Rights {
            me,
            now: now.server,
        };
        let allowed = match doing {
            Doing::Create => rights.create(),
            Doing::Edit => rights.edit(),
            Doing::Delete => rights.delete(),
        };
        allowed.map_err(|why| words::refusal(why).to_owned())
    }

    /// The same for everything but writing in a note, which needs a connection.
    pub fn now_may(&self, doing: Doing, now: Now) -> Result<(), String> {
        self.may(doing, now)?;
        if self.online {
            Ok(())
        } else {
            Err(words::OFFLINE.into())
        }
    }

    /// Whether the server hasn't answered this one yet.
    pub fn is_busy(&self, act: u64) -> bool {
        self.acts.contains_key(&act)
    }

    /// Makes, changes or deletes something. [`Say::Acted`] with the number says what came of
    /// it, and the library then follows by itself. Ask before something is deleted.
    pub fn act(&mut self, act: impl Into<Act>, now: Now) -> (u64, Out) {
        let act = act.into();
        let allowed = self.now_may(act.doing(), now);
        let creates = matches!(act, Act::CreateNote(_));
        self.begin(allowed, now, |this, number, out| {
            this.resume(number, Acting::Plain(creates), act, out);
        })
    }

    /// Puts a note into a folder, or takes it out of every one.
    pub fn file(&mut self, note: &Id, folder: Option<Id>, now: Now) -> (u64, Out) {
        self.change(note, What::File(folder), now)
    }

    pub fn tag(&mut self, note: &Id, tag: &Id, on: bool, now: Now) -> (u64, Out) {
        self.change(note, What::Tag(tag.clone(), on), now)
    }

    pub(crate) fn change(&mut self, note: &Id, what: What, now: Now) -> (u64, Out) {
        let allowed = self.now_may(Doing::Edit, now);
        let change = Change {
            note: note.clone(),
            what,
            tries: 0,
        };
        self.begin(allowed, now, |this, number, out| {
            let listed = this.summary(note);
            let open = this.pages.get(note).and_then(Page::note);
            let open = open.map(|note| &note.summary);
            let newest = listed
                .into_iter()
                .chain(open)
                .max_by_key(|one| one.revision);
            match newest.cloned() {
                Some(newest) => this.send(number, change, &newest, out),
                None => out.say(Say::Acted {
                    act: number,
                    result: Err(words::NOT_OPEN.into()),
                }),
            }
        })
    }

    fn begin(
        &mut self,
        allowed: Result<(), String>,
        now: Now,
        start: impl FnOnce(&mut Self, u64, &mut Out),
    ) -> (u64, Out) {
        let mut out = Out::default();
        let act = self.number();
        match allowed {
            Ok(()) => start(self, act, &mut out),
            Err(why) => {
                let result = Err(why);
                out.say(Say::Acted { act, result });
            }
        }
        (act, self.finish(out, now))
    }

    fn send(&mut self, act: u64, change: Change, over: &NoteSummary, out: &mut Out) {
        match change.over(over) {
            Some(command) => self.resume(act, Acting::Change(change), command, out),
            None => out.say(Say::Acted {
                act,
                result: Ok(()),
            }),
        }
    }

    /// The answer to [`Want::Change`](crate::Want::Change) with this number.
    pub fn done(&mut self, act: u64, result: Result<Value, Failure>, now: Now) -> Out {
        let mut out = Out::default();
        match self.acts.remove(&act) {
            // Access has ended since.
            None => {}
            Some(Acting::Save(note)) => {
                let result = result.map(|value| value.as_i64().unwrap_or_default());
                self.saved(&note, result, now, &mut out);
            }
            Some(Acting::New(from, text)) => match result {
                Ok(value) => {
                    let page = self.pages.get(&from);
                    // Someone can have gone on writing here.
                    let same = |page: &Page| page.title() == text.title && page.body() == text.body;
                    if page.is_some_and(same) {
                        out = self.with(&from, now, |page, _| page.give_up(now));
                    }
                    created(&value, &mut out);
                }
                Err(error) => out.tell(from, &error.message),
            },
            Some(Acting::Plain(creates)) => {
                if let (true, Ok(value)) = (creates, &result) {
                    created(value, &mut out);
                }
                let result = result.map(drop).map_err(|error| error.message);
                out.say(Say::Acted { act, result });
            }
            Some(Acting::Change(change)) => self.did(act, change, result, &mut out),
        }
        self.go_all(now, &mut out);
        self.finish(out, now)
    }

    fn did(&mut self, act: u64, mut change: Change, result: Result<Value, Failure>, out: &mut Out) {
        let result = match result {
            Ok(_) => {
                self.outdated(&change.note);
                if matches!(change.what, What::Text(..)) {
                    out.say(Say::Restored(change.note));
                }
                Ok(())
            }
            Err(error) if error.code == Code::Conflict && matches!(change.what, What::Text(..)) => {
                self.outdated(&change.note);
                Err(words::CHANGED.into())
            }
            Err(error) if error.code == Code::Conflict && change.tries < TRIES => {
                change.tries += 1;
                let note = change.note.clone();
                self.acts.insert(act, Acting::Change(change));
                self.ask(Asked::Revise(act), GetNote { note }, out);
                return;
            }
            Err(error) if error.code == Code::Conflict => Err(words::TOO_BUSY.into()),
            Err(error) => Err(error.message),
        };
        out.say(Say::Acted { act, result });
    }

    /// Somebody was faster, and this is what the note is now.
    pub(crate) fn revised(
        &mut self,
        act: u64,
        answer: Result<Note, Failure>,
        now: Now,
        out: &mut Out,
    ) {
        let Some(Acting::Change(change)) = self.acts.remove(&act) else {
            return;
        };
        let allowed = self.now_may(Doing::Edit, now);
        let note = answer.map_err(|error| error.message);
        match allowed.and(note) {
            Ok(note) => self.send(act, change, &note.summary, out),
            Err(why) => {
                let result = Err(why);
                out.say(Say::Acted { act, result });
            }
        }
    }
}

fn created(value: &Value, out: &mut Out) {
    if let Some(note) = value.as_str().and_then(Id::new) {
        out.say(Say::Created(note));
    }
}
