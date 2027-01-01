//! An open channel, conversation or thread: its rows, its field, and what someone can do
//! with a message. `aulora-conversation` keeps all of it current.

use aulora_account::{Do, Lists, Now};
use aulora_api::{
    Id,
    chat::{Message, System},
};
use aulora_api_client::Secret;
use aulora_boards::Post;
use aulora_client_chat::{
    Rights, Unsent, lines,
    text::{Unsendable, check},
    typing,
};
use aulora_conversation::{
    About, Change, Conversation, Line, Now as Clock, Out, Place, Say, Slot, Talks, nameable,
};
use serde::{Deserialize, Serialize};

use crate::{
    Client, Pane, board,
    calling::Cue,
    channels, drive,
    files::{self, File, Going},
    naming::Offer,
    people::Ink,
    pictures::What,
    reacting::in_words,
    services::Card,
    text::{self, Mark},
    view::{Action, Button, Face, Row, Shape, Typed, View},
};

pub(crate) const GONE: &str = "You can’t see this conversation any more.";
pub(crate) const MISSING: &str =
    "This conversation isn’t on this phone. It opens once you’re connected.";
const DELETED: &str = "Message deleted";
const NO_CHANCE: &str = "This phone can’t make a new message right now. Try again.";
/// How many emojis the menu of a message offers, so that a thumb can reach the rest.
const QUICK: usize = 6;

/// So many messages below the last one in view are worth a button to the end.
const FAR: usize = 10;

/// A channel or conversation that is open, or a thread in it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Room {
    /// Each run of the app counts its accounts anew, so this isn't saved.
    #[serde(skip)]
    pub account: u64,
    pub channel: Id,
    /// The message that the thread is about.
    pub thread: Option<Id>,
}

impl Room {
    fn place(&self) -> Place {
        self.thread.clone().map_or(Place::Channel, Place::Thread)
    }

    pub(crate) fn slot(&self) -> Slot {
        self.thread.clone().map_or(Slot::Channel, Slot::Thread)
    }

    fn at(&self) -> (u64, &Id) {
        (self.account, &self.channel)
    }

    /// Several rooms share a conversation, and this names the view of each.
    fn view(&self) -> u32 {
        u32::from(self.thread.is_some())
    }
}

/// What someone wanted to send while a question about one of its files was open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    slot: Slot,
    text: String,
    replies_to: Option<Id>,
    /// It replies to a message that wasn't here yet.
    awaits_quote: bool,
    /// It goes to the channel too.
    also: bool,
}

impl Wanted {
    /// Whether what would go now is what they wanted then.
    pub(crate) fn is_still(&self, now: &Self) -> bool {
        // The message that it replies to may have come meanwhile. Whoever chooses another one
        // takes the whole wish back.
        let has_come = self.awaits_quote && !now.awaits_quote && now.replies_to.is_some();
        let quotes_same = (&self.replies_to, self.awaits_quote)
            == (&now.replies_to, now.awaits_quote)
            || has_come;
        quotes_same && (&self.slot, &self.text, self.also) == (&now.slot, &now.text, now.also)
    }
}

/// What someone does with a message, or with one that waits to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// Shows everything below.
    Choose,
    Reply,
    Thread,
    React(String, bool),
    /// Goes to this message, which it replies to.
    GoTo(Id),
    /// Opens all emojis, to react with one.
    PickEmoji,
    Copy,
    /// A link in it.
    Open(String),
    /// What a card below it does.
    Follow(Box<Action>),
    /// Shows others what a link in it leads to, after a question, or hides that.
    ShowLink(String, bool),
    /// Goes to a channel that it names.
    Visit(Id),
    /// A file in it.
    OpenFile(Id),
    /// Sends a message that waits, but not this file of it.
    Without(u64),
    /// Sends this file of it, although it may say where it was taken.
    Anyway(u64),
    Edit,
    Pin(bool),
    /// Asks first.
    Delete,
    Retry,
    Discard,
}

/// Where a button over the list leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jump {
    Unread,
    Newest,
}

/// What the app has to do at once, beyond drawing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hint {
    /// Have the screen reader say it.
    Say(String),
    Copy(String),
    /// The same with something that nobody else may see, such as a key. Tell the system so, and
    /// keep it off other devices.
    CopySecret(Secret),
    /// Hand this to the system, for another app that someone chooses.
    Share(Secret),
    /// Open an authenticator app with this address. It has a key in it. If there is no such app,
    /// say that the key can be typed.
    Authenticator(Secret),
    /// Let someone choose one picture for their profile. Make it ready with
    /// [`portrait`](crate::chores::portrait), and hand it to [`Client::portrait`].
    Picture(u64),
    /// Let someone choose files for Drive, from there, and only one for a new version. Give each
    /// to [`Client::add_file`].
    Files(u64, drive::Goes, drive::Way),
    /// Open this address in the browser.
    Open(String),
    /// Bring this row into view.
    Show(Room, i64),
    /// Go to the end of the list.
    End(Room),
    /// Go to the field, and open the keyboard.
    Write(Room),
    /// Load this file, and save it where someone finds it. The name is safe to use.
    Save {
        account: u64,
        file: What,
        name: String,
        mime: Option<String>,
        size: u64,
    },
    /// Open the file that the app saved last in another app that can show it. It is this one of
    /// a message, by its account. Only an app that calls [`Client::saved`] gets it.
    OpenSaved(u64, Id),
    /// Add the files that another app shares to this conversation, as if they had been picked
    /// here. It comes once after [`Client::share`].
    Shared(Room),
    /// Go to the question about this file above the field. Someone has to answer it first, and
    /// then the message goes by itself.
    Ask(Room, u64),
    /// Let someone choose photos or files for this card, by its account, and add each with
    /// [`Client::attach_to_card`].
    Choose(u64, Id, board::Source),
    /// Someone wants to be heard in a call. Ask the system for the microphone, or look whether it
    /// is allowed by now, and call [`Client::microphone`]. A system can only ask while the app is
    /// in front: until then, [`Call::wants_microphone`](crate::calling::Call::wants_microphone)
    /// stays true.
    Microphone,
    /// The same for the camera, with [`Client::camera`]. Say in the system's question that others
    /// in a call will see them.
    Camera,
    /// Show the small window with a picture of the call. Say with [`Client::floats`] once it is
    /// there, and once it is gone.
    Float,
    /// Someone wants to share the screen of this phone in a call. Have the system ask them, each
    /// time anew, and call [`Client::screen`].
    Screen,
    /// A short sound in a call, and how loud, up to 100.
    Cue(Cue, u8),
    /// A short vibration, because someone chose, made or sent something. Never the only sign of
    /// it, and never for a long press, where the system does that.
    Tick,
    /// Write this into a plain file of the app, in place of what was there, for
    /// [`Client::use_call_settings`] at the next start. It has nothing that somebody wrote.
    KeepCalls(String),
    /// The same with a file of its own, for [`Client::use_hiding`]. If that fails, say
    /// [`UNKEPT`](crate::hiding::UNKEPT). What counts now is in [`Client::hides_itself`].
    KeepHiding(String),
    /// Something else had the sound of a call. Try to get it back, and say what came of it with
    /// [`Client::call_sound`]: [`Sound::Returned`](crate::calling::Sound::Returned), or
    /// [`Sound::Interrupted`](crate::calling::Sound::Interrupted) again.
    TakeSound,
    /// After [`Client::pause`]: the system can stop the app now.
    Rested,
    /// Open this app's page in the phone's store.
    Store,
    /// Nobody needs the sign-ins of 1.x any more, nor its unsent messages if `messages` says
    /// so. It is for [`Disk::leave`](crate::arriving::Disk::leave).
    Leave1x {
        messages: bool,
    },
    /// Somebody deleted this account, so what 1.x has of it goes too. It is for
    /// [`Disk::forget`](crate::arriving::Disk::forget). An iPhone also empties the cache that the
    /// system kept of 1.x's requests.
    Forget1x {
        user: Id,
        address: String,
    },
}

/// Names a row while its message is there, with something that differs when it does.
pub type Key = (i64, (u64, u64, u64));

/// All that a room shows, except for the rows themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    pub keys: Vec<Key>,
    /// Who is typing.
    pub typing: Option<String>,
    pub field: Field,
    /// Buttons that lie over the list.
    pub jumps: Vec<Button>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// Put this into the field. Nothing while it has the right text already, so that a
    /// keyboard which is composing is left alone.
    pub fill: Option<String>,
    /// What the text is for, if it isn't just a message.
    pub cue: Option<String>,
    pub is_edit: bool,
    /// Why nobody can write here. It stands in place of the field.
    pub refusal: Option<String>,
    /// What is wrong with the text.
    pub problem: Option<String>,
    /// Whether the button beside the field does anything now. Show it as disabled otherwise.
    pub can_send: bool,
    /// Where the caret goes with `fill`, in UTF-16 units. Otherwise it goes to the end.
    pub caret: Option<usize>,
    /// Names for what someone is typing. [`Client::complete`] takes one.
    pub offers: Vec<Offer>,
    /// What goes with the message.
    pub files: Vec<Going>,
    /// Whether someone can add files, with [`Client::attach`].
    pub may_attach: bool,
    /// A switch "Also send to channel", and whether it is on. [`Client::also`] turns it.
    /// Nothing where there is no such choice.
    pub also: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Message(String),
    /// A line that the server wrote, with who did it.
    Happened(String),
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Here,
    Sending,
    Failed(String),
}

/// The beginning of the message that another one replies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub author: String,
    pub text: String,
    /// Goes to that message. Nothing if it is deleted.
    pub tap: Option<Action>,
}

/// An emoji below a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    /// This person is among them.
    pub mine: bool,
    /// What a screen reader says for it, with the emoji's name.
    pub spoken: String,
    /// Gives it too, or takes it back, whichever it was when this was drawn. Nothing if this
    /// person may not.
    pub tap: Option<Action>,
}

/// One message as a row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub message: Id,
    pub author: String,
    /// What the author is, beside the name, if it isn't a person. Whoever may make one can call
    /// it like a member.
    pub label: Option<&'static str>,
    /// Before the name, at the first of several messages of the same person.
    pub face: Option<Face>,
    /// The color of the name, from a role.
    pub ink: Option<Ink>,
    /// It can stand under the name over the message before. Compare the days too.
    pub joined: bool,
    /// The unread messages begin here.
    pub fresh: bool,
    /// Unix milliseconds. Nothing while it waits to be sent.
    pub at: Option<i64>,
    /// The time of the message before.
    pub before: Option<i64>,
    pub quote: Option<Quote>,
    pub text: Text,
    /// How parts of the text look. An outer one comes before those inside it.
    pub marks: Vec<Mark>,
    /// Below the text. Then the text can be empty.
    pub files: Vec<File>,
    /// The same for a message that waits for its files.
    pub going: Vec<Going>,
    /// Below all that, such as that it was edited.
    pub notes: Vec<String>,
    pub reactions: Vec<Reaction>,
    /// How many have replied, and who. It opens the thread.
    pub replies: Option<(String, Action)>,
    /// What the links in it lead to, below the files.
    pub cards: Vec<Card>,
    /// It names this person.
    pub for_me: bool,
    pub state: State,
}

impl Said {
    /// What a screen reader says for the whole row. `time` is that of the message, as the
    /// phone writes it.
    pub fn spoken(&self, time: Option<&str>) -> String {
        let mut out = String::new();
        if self.fresh {
            out.push_str("New. ");
        }
        out.push_str(&self.author);
        if let Some(label) = self.label {
            out.push_str(", ");
            out.push_str(label);
        }
        if let Some(time) = time {
            out.push_str(", ");
            out.push_str(time);
        }
        if let Some(Quote { author, text, .. }) = &self.quote {
            out.push_str(&format!(", in reply to {author}: {text}"));
        }
        out.push_str(match self.text {
            Text::Happened(_) => " ",
            Text::Message(_) | Text::Deleted => ": ",
        });
        out.push_str(self.words());
        let files = self.files.iter().map(File::spoken);
        let files = files.chain(self.going.iter().map(Going::spoken));
        for (at, file) in files.enumerate() {
            if at > 0 || !self.words().is_empty() {
                out.push_str(". ");
            }
            out.push_str(&file);
        }
        let reactions = self.reactions.iter().map(|one| &one.spoken);
        for card in &self.cards {
            out.push_str(". ");
            out.push_str(&card.spoken());
        }
        let replies = self.replies.iter().map(|(words, _)| words);
        for words in self.notes.iter().chain(reactions).chain(replies) {
            out.push_str(". ");
            out.push_str(words);
        }
        match &self.state {
            State::Here => {}
            State::Sending => out.push_str(". Sending"),
            State::Failed(why) => out.push_str(&format!(". Not sent: {why}")),
        }
        out
    }

    pub fn words(&self) -> &str {
        match &self.text {
            Text::Message(text) | Text::Happened(text) => text,
            Text::Deleted => DELETED,
        }
    }
}

pub(crate) fn many(count: u32, one: &str, more: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {more}")
    }
}

fn happened(system: &System) -> String {
    lines::happened(system)
        // Another feature draws its own later.
        .unwrap_or("did something that this version can’t show")
        .into()
}

fn quote(lists: &Lists, room: &Room, message: &Message) -> Option<Quote> {
    let to = message.reply_to.as_ref()?;
    let text = match to.excerpt.as_deref() {
        None => DELETED,
        Some("") => "Earlier message",
        Some(text) => text,
    };
    let go = Does::GoTo(to.id.clone());
    let go = Action::Message(room.clone(), message.id.clone(), go);
    Some(Quote {
        author: lists.called(&to.author).to_owned(),
        text: text.to_owned(),
        tap: to.excerpt.is_some().then_some(go),
    })
}

fn reactions(room: &Room, message: &Message, may_react: bool) -> Vec<Reaction> {
    let each = message.reactions.iter().map(|one| {
        let count = many(one.count, "reaction", "reactions");
        let mine = if one.mine { ", with yours" } else { "" };
        let does = Does::React(one.emoji.clone(), !one.mine);
        Reaction {
            spoken: in_words(&format!("{} {count}{mine}", one.emoji), &[&one.emoji]),
            emoji: one.emoji.clone(),
            count: one.count,
            mine: one.mine,
            tap: may_react.then(|| Action::Message(room.clone(), message.id.clone(), does)),
        }
    });
    each.collect()
}

/// Nothing in a thread, which is where they are.
fn replies(lists: &Lists, room: &Room, message: &Message) -> Option<(String, Action)> {
    let replies = message.replies.as_ref();
    let replies = replies.filter(|_| room.thread.is_none())?;
    let people: Vec<&str> = replies.people.iter().map(|id| lists.called(id)).collect();
    let count = many(replies.count, "reply", "replies");
    let open = Action::Message(room.clone(), message.id.clone(), Does::Thread);
    Some((format!("{count} from {}", people.join(", ")), open))
}

fn notes(message: &Message) -> Vec<String> {
    let mut notes = vec![];
    if message.pinned_at.is_some() {
        notes.push("Pinned".into());
    }
    if message.edited_at.is_some() {
        notes.push("Edited".into());
    }
    notes
}

fn said(
    lists: &Lists,
    me: &Id,
    talks: &Talks,
    talk: &Conversation,
    room: &Room,
    at: usize,
    may_react: impl Fn(&Message) -> bool,
) -> Option<Said> {
    let line = line(talk, room)?;
    let Some(row) = line.row(at) else {
        let unsent = talk.unsent(&room.place()).nth(at - line.len())?;
        return Some(unsent_row(lists, me, unsent));
    };
    let message = row.message;
    let before = at.checked_sub(1).and_then(|at| line.row(at));
    let deleted = message.deleted_at.is_some();
    let mut marks = vec![];
    let text = match (&message.system, &message.body) {
        _ if deleted => Text::Deleted,
        (Some(system), _) => Text::Happened(happened(system)),
        (None, Some(body)) => {
            let (text, found) = text::draw(lists, me, body, &message.mentions);
            marks = found;
            Text::Message(text)
        }
        (None, None) => Text::Message("This message can’t be opened.".into()),
    };
    let is_there = (!deleted).then_some(message);
    let mentions = &message.mentions;
    Some(Said {
        message: message.id.clone(),
        author: lists.called(&message.author).to_owned(),
        // `Client::said` knows the next two.
        face: None,
        ink: None,
        // This comes with the names of bots and webhooks.
        label: None,
        joined: row.joined,
        fresh: row.fresh,
        at: Some(message.at),
        before: before.map(|row| row.message.at),
        quote: is_there.and_then(|message| quote(lists, room, message)),
        text,
        marks,
        files: if deleted {
            vec![]
        } else {
            let files = message.attachments.iter();
            files.map(|id| File::new(id, talks.file(id))).collect()
        },
        going: vec![],
        notes: is_there.map(notes).unwrap_or_default(),
        reactions: is_there.map_or_else(Vec::new, |message| {
            reactions(room, message, may_react(message))
        }),
        replies: is_there.and_then(|message| replies(lists, room, message)),
        // So does it with these.
        cards: vec![],
        for_me: message.mentions_me || mentions.everyone || mentions.here,
        state: State::Here,
    })
}

fn unsent_row(lists: &Lists, me: &Id, unsent: &Unsent) -> Said {
    let message = &unsent.message;
    let (text, marks) = text::draw(lists, me, &message.body, &message.mentions);
    Said {
        message: unsent.id.clone(),
        author: "You".into(),
        label: None,
        face: None,
        ink: None,
        joined: false,
        fresh: false,
        at: None,
        before: None,
        quote: None,
        text: Text::Message(text),
        marks,
        files: vec![],
        going: vec![],
        // They have arrived, and only the message itself is still on its way.
        notes: match message.attachments.len() as u32 {
            0 => vec![],
            count => vec![many(count, "file", "files")],
        },
        reactions: vec![],
        replies: None,
        cards: vec![],
        for_me: false,
        state: match &unsent.failed {
            Some(why) => State::Failed(why.clone()),
            None => State::Sending,
        },
    }
}

fn line<'a>(talk: &'a Conversation, room: &Room) -> Option<&'a Line> {
    match &room.thread {
        Some(root) => talk.thread(root).map(|thread| &thread.line),
        None => Some(talk.messages()),
    }
}

/// Everyone whose name this message shows.
fn named(message: &Message) -> impl Iterator<Item = &Id> {
    let quoted = message.reply_to.iter().map(|quote| &quote.author);
    let replied = message.replies.iter().flat_map(|replies| &replies.people);
    std::iter::once(&message.author)
        .chain(quoted)
        .chain(replied)
}

impl Client {
    pub(crate) fn talk(&self, room: &Room) -> Option<&Conversation> {
        self.rooms.get(room.account, &room.channel)
    }

    /// The phone has looked, and has nothing of this conversation. A thread says by itself why it
    /// can't be shown.
    pub(crate) fn is_missing(&self, room: &Room) -> bool {
        room.thread.is_none() && self.talk(room).is_some_and(Conversation::is_missing)
    }

    pub(crate) fn lists(&self, room: &Room) -> Option<&Lists> {
        self.accounts.account(room.account).map(|own| &own.lists)
    }

    pub(crate) fn rights<T>(
        &self,
        room: &Room,
        now: Now,
        ask: impl FnOnce(Rights<'_>) -> T,
    ) -> Option<T> {
        let account = self.accounts.account(room.account)?;
        Some(ask(Rights {
            channel: account.lists.channel(&room.channel)?,
            user: &account.kept.user,
            timeout_until: account.lists.me()?.timeout_until,
            now: account.server_time(now.ticks).unwrap_or(now.unix),
        }))
    }

    /// The message that a room's field changes, or where a new one is written.
    pub(crate) fn slot(&self, room: &Room) -> Slot {
        match self.editing.get(room) {
            Some(message) => Slot::Edit(message.clone()),
            None => room.slot(),
        }
    }

    pub(crate) fn with(
        &mut self,
        room: &Room,
        now: Now,
        decide: impl FnOnce(&mut Conversation, Clock) -> Out,
    ) -> Vec<Do> {
        if self.is_leaving(room.account) {
            return vec![];
        }
        let mut out = self.rooms.with(&mut self.accounts, room.at(), now, decide);
        self.settled(&mut out, now);
        out
    }

    fn wanted(&self) -> Vec<Room> {
        let mut all: Vec<Room> = self.panes.all().filter_map(Pane::room).cloned().collect();
        // The list of pinned messages needs its conversation, and nobody reads that there.
        for pane in self.panes.all() {
            if let Pane::Pins(room) = pane
                && !all.contains(room)
            {
                all.push(room.clone());
            }
        }
        all
    }

    /// Opens the conversations of whatever is open now, and closes the others. Then passes
    /// on what they said, which can open something else.
    pub(crate) fn sync(&mut self, now: Now) -> Vec<Do> {
        let mut out = self.follow_notes(now);
        out.extend(self.follow_panes(now));
        while !self.rooms.says.is_empty() || self.wanted() != self.shown {
            for (account, say) in std::mem::take(&mut self.rooms.says) {
                out.extend(self.hear(account, say));
            }
            out.extend(self.follow_panes(now));
        }
        out.extend(self.follow_settings(now));
        out.extend(self.follow_threads());
        out.extend(self.follow_inside());
        out.extend(self.follow_services(now));
        out.extend(self.follow_people(now));
        out.extend(self.follow_drive(now));
        out.extend(self.follow_making(now));
        out.extend(self.follow_boards(now));
        out.extend(self.name_readers());
        self.check_picker();
        let panes = &self.panes;
        if !panes
            .all()
            .any(|pane| matches!(pane, Pane::Licences | Pane::Licence(_)))
        {
            self.licences = None;
        }
        self.rescued
            .retain(|(account, _)| panes.open(account).contains(&Pane::Rescued));
        out
    }

    fn follow_panes(&mut self, now: Now) -> Vec<Do> {
        let wanted = self.wanted();
        let mut out = vec![];
        // A view that nobody sees any more reads nothing.
        let top = self.panes.top().and_then(Pane::room).cloned();
        let top = top.filter(|_| self.accounts.enter().is_none() && self.sharing.is_none());
        if let Some(seen) = self.seen.take_if(|seen| top.as_ref() != Some(&*seen)) {
            let view = seen.view();
            out.extend(
                self.rooms
                    .with(&mut self.accounts, seen.at(), now, |talk, now| {
                        talk.hide(view, now)
                    }),
            );
        }
        for gone in self.shown.iter().filter(|room| !wanted.contains(room)) {
            let still = wanted.iter().any(|room| room.at() == gone.at());
            if let (Some(root), true) = (&gone.thread, still) {
                let close = |talk: &mut Conversation, _| {
                    talk.close_thread(root);
                    Out::default()
                };
                let at = gone.at();
                out.extend(self.rooms.with(&mut self.accounts, at, now, close));
            } else if !still {
                let accounts = &mut self.accounts;
                let close = |talks: &mut Talks| talks.close(accounts, &gone.channel, now);
                out.extend(self.rooms.act(gone.account, now, close));
            }
        }
        for new in wanted.iter().filter(|room| !self.shown.contains(room)) {
            let accounts = &mut self.accounts;
            let open = |talks: &mut Talks| talks.open(accounts, &new.channel, now);
            out.extend(self.rooms.act(new.account, now, open));
            if let Some(root) = &new.thread {
                let open = |talk: &mut Conversation, now| talk.open_thread(root.clone(), now);
                let at = new.at();
                out.extend(self.rooms.with(&mut self.accounts, at, now, open));
            }
        }
        self.editing.retain(|room, _| wanted.contains(room));
        self.sending.retain(|room, _| wanted.contains(room));
        self.also.retain(|room| wanted.contains(room));
        self.lasts.retain(|room, _| wanted.contains(room));
        self.written.retain(|room, _| wanted.contains(room));
        self.problems.retain(|room, _| wanted.contains(room));
        self.readings.retain(|room, _| wanted.contains(room));
        self.carets.retain(|room, _| wanted.contains(room));
        self.naming.retain(|room| wanted.contains(room));
        self.shown = wanted;
        out
    }

    fn hear(&mut self, account: u64, say: Say) -> Vec<Do> {
        let room = |channel, place| Room {
            account,
            channel,
            thread: match place {
                Place::Channel => None,
                Place::Thread(root) => Some(root),
            },
        };
        match say {
            Say::Rows {
                channel,
                place,
                change: Change::Inserted { rows, .. },
            } => {
                let new: Vec<Id> = rows.into_iter().map(|key| key.id).collect();
                return self.look_up(&room(channel, place), &new);
            }
            Say::Rows {
                channel,
                place,
                change: Change::Changed { row, .. },
            } => {
                return self.look_up(&room(channel, place), &[row.id]);
            }
            Say::Found => return self.found(account, self.now),
            Say::Rows { .. } | Say::Unsent => {}
            // Whoever draws a row or the field asks for these.
            Say::Added | Say::Files(_) => {}
            Say::Sources => self.rooms.sources(account),
            Say::Rested => self.rested(account),
            // The phones ask about a file before they hand it over.
            Say::Send { .. } => {}
            // Whoever posted it knows it. The others have none with this ID.
            Say::Written { id, result } => {
                let (now, own) = (self.now, result.clone());
                let mut out =
                    self.with_boards(account, now, |boards, now| boards.written(&id, own, now));
                out.extend(self.posted(account, &id, result));
                return out;
            }
            // The services look at it with everything else, in `follow_services`.
            Say::Posted => return self.tell_posted(account),
            // The menu of a message asks for them, and the picker keeps its own.
            Say::Recent => {}
            Say::Show {
                channel,
                place,
                message,
            } => {
                let room = room(channel, place);
                // A link can lead into a thread that isn't open yet.
                let mut panes = self.panes.open(&account).iter();
                if !panes.any(|pane| pane.room() == Some(&room)) {
                    self.panes.push(account, Pane::Room(room.clone()));
                }
                let talk = self.rooms.get(account, &room.channel);
                let line = talk.and_then(|talk| line(talk, &room));
                let found = line.and_then(|line| line.row(line.position(&message)?));
                if let Some(row) = found {
                    let seq = row.message.seq;
                    self.hints.push(Hint::Show(room, seq));
                }
            }
            Say::End { channel, place } => self.hints.push(Hint::End(room(channel, place))),
            Say::Speak(message) => {
                let lists = self.accounts.account(account).map(|own| &own.lists);
                let author = lists.map_or("…", |lists| lists.called(&message.author));
                let text = message.body.as_deref().unwrap_or_default();
                self.hints.push(Hint::Say(format!("{author}: {text}")));
            }
            Say::Tell(text) => self.tell(&text),
            Say::Rescue { words, .. } => {
                let texts: Vec<String> = words.into_iter().map(|one| one.text).collect();
                self.rescued.push((account, texts.join("\n\n")));
                // Also behind whatever else is open now. Nobody is taken away from that.
                self.panes.add(account, Pane::Rescued);
            }
        }
        vec![]
    }

    /// What isn't a message can go the way of messages, which survives the end of the app.
    pub(crate) fn post(&mut self, account: u64, post: Post) -> Vec<Do> {
        let now = self.now;
        match post {
            Post::New(posting) => {
                let post = |talks: &mut Talks| talks.post(posting, now);
                self.rooms.act(account, now, post)
            }
            Post::Again(failed) => {
                let Some(new) = self.accounts.new_id() else {
                    self.tell(NO_CHANCE);
                    // It is still there as it was.
                    return self.tell_posted(account);
                };
                let accounts = &mut self.accounts;
                let retry = |talks: &mut Talks| talks.retry(accounts, failed, new, now);
                self.rooms.act(account, now, retry)
            }
            Post::GiveUp(id) => {
                let accounts = &mut self.accounts;
                let discard = |talks: &mut Talks| talks.discard(accounts, id, now);
                self.rooms.act(account, now, discard)
            }
        }
    }

    /// Tells the sections what of that is still on its way, or was refused.
    fn tell_posted(&mut self, account: u64) -> Vec<Do> {
        let talks = self.rooms.talks(account);
        let posted = talks.map(|talks| talks.posted().to_vec());
        let (posted, now) = (posted.unwrap_or_default(), self.now);
        self.with_boards(account, now, |boards, now| boards.posted(&posted, now))
    }

    /// Finds out what these messages show beside their text: people, and files.
    fn look_up(&mut self, room: &Room, messages: &[Id]) -> Vec<Do> {
        let talk = self.rooms.get(room.account, &room.channel);
        let Some(line) = talk.and_then(|talk| line(talk, room)) else {
            return vec![];
        };
        let found = messages.iter().filter_map(|id| line.position(id));
        let found = found.filter_map(|at| Some(line.row(at)?.message));
        let found: Vec<&Message> = found.collect();
        let people = found.iter().flat_map(|message| named(message));
        let people = people.cloned().collect();
        let there = found.iter().filter(|message| message.deleted_at.is_none());
        let files = there.flat_map(|message| &message.attachments);
        let files: Vec<Id> = files.cloned().collect();
        let words = found.iter().map(|message| {
            let body = message
                .body
                .as_ref()
                .filter(|_| message.deleted_at.is_none());
            (message.id.clone(), body.cloned().unwrap_or_default())
        });
        let words: Vec<(Id, String)> = words.collect();
        let mut out = self.accounts.ask_names(room.account, people);
        out.extend(self.see_links(room.account, words));
        if !files.is_empty() {
            let (accounts, now) = (&mut self.accounts, self.now);
            let describe = |talks: &mut Talks| talks.describe(accounts, &room.channel, files, now);
            out.extend(self.rooms.act(room.account, now, describe));
        }
        out
    }

    /// What a room shows now.
    pub fn board(&mut self, room: &Room, now: Now) -> Option<Board> {
        let renamed = self.lists(room)?.renamed();
        let talk = self.rooms.get(room.account, &room.channel)?;
        let talks = self.rooms.talks(room.account)?;
        let line = line(talk, room)?;
        let may_react = |message: &Message| {
            !message.reactions.is_empty()
                && self.rights(room, now, |rights| rights.react(message).is_ok()) == Some(true)
        };
        let mut keys: Vec<Key> = line
            .keys()
            .enumerate()
            .map(|(at, key)| {
                let row = line.row(at);
                let files = row.map_or(0, |row| files::seen(talks, row.message));
                // Its reactions become buttons, or stop being any.
                let may = row.is_some_and(|row| may_react(row.message));
                let look = row.map_or(0, |row| self.look_of(room.account, &row.message.author));
                let plays = row.map_or(0, |row| {
                    self.plays_look(room.account, &row.message.attachments)
                });
                let who = renamed.wrapping_add(look).wrapping_add(plays);
                let cards = row.map_or(0, |row| self.cards_look(room.account, &row.message.id));
                (
                    key.seq,
                    (key.revision, who, cards | (files << 1) | u64::from(may)),
                )
            })
            .collect();
        // What waits stands after the newest message, and not after an old page.
        if !line.has_newer() {
            let account = self.accounts.account(room.account)?;
            for unsent in talk.unsent(&room.place()) {
                let id = self.numbers.of(account, format!("unsent {}", unsent.id));
                let going = talks.waits_for(&unsent.id);
                let going = files::going(&self.coming, room.account, &going);
                let failed = u64::from(unsent.failed.is_some());
                keys.push((-id - 1, (failed, 0, files::look(&going))));
            }
        }
        let clock = Clock {
            ticks: now.ticks,
            server: self.server_time(room, now),
        };
        let lists = self.lists(room)?;
        let typists = talk.typing(&room.place(), clock);
        let typists: Vec<String> = typists
            .iter()
            .map(|user| lists.called(user).to_owned())
            .collect();
        Some(Board {
            keys,
            typing: typing::line(&typists),
            field: self.field(room, now)?,
            jumps: self.jumps(room),
        })
    }

    /// What lies over the list, to get to where someone probably wants to be.
    fn jumps(&self, room: &Room) -> Vec<Button> {
        let Some(line) = self.talk(room).and_then(|talk| line(talk, room)) else {
            return vec![];
        };
        let mut jumps = vec![];
        // The list begins at the first unread message, unless that is too far up.
        if room.thread.is_none() && line.unread_before() {
            let first = Action::Jump(room.clone(), Jump::Unread);
            jumps.push(Button::other(first, "Jump to first unread"));
        }
        let below = || {
            let last = self.lasts.get(room)?;
            let seqs = line.keys().map(|key| key.seq);
            Some(seqs.filter(|seq| seq > last).count())
        };
        if line.has_newer() || below().is_some_and(|below| below >= FAR) {
            let newest = Action::Jump(room.clone(), Jump::Newest);
            jumps.push(Button::other(newest, "Newest messages"));
        }
        jumps
    }

    pub(crate) fn jump(&mut self, room: &Room, jump: Jump, now: Now) -> Vec<Do> {
        self.with(room, now, |talk, now| match jump {
            Jump::Unread => talk.first_unread(now),
            Jump::Newest => talk.newest(&room.place(), now),
        })
    }

    pub(crate) fn follow_thread(&mut self, room: &Room, on: bool, now: Now) -> Vec<Do> {
        let Some(root) = room.thread.clone() else {
            return vec![];
        };
        self.with(room, now, |talk, now| talk.follow_thread(root, on, now))
    }

    /// Whether the reply that someone writes goes to the channel too. Nothing where that can't
    /// be.
    pub(crate) fn also_there(&self, room: &Room, now: Now) -> Option<bool> {
        room.thread.as_ref()?;
        let may = self.rights(room, now, |rights| rights.send().is_ok());
        let may = may == Some(true) && !self.editing.contains_key(room);
        may.then(|| self.also.contains(room))
    }

    /// Someone turned that switch.
    pub fn also(&mut self, room: &Room, on: bool) {
        let is_other = if on {
            self.also.insert(room.clone())
        } else {
            self.also.remove(room)
        };
        if is_other {
            // They said where it goes before that.
            self.sending.remove(room);
        }
    }

    fn server_time(&self, room: &Room, now: Now) -> i64 {
        let account = self.accounts.account(room.account);
        let known = account.and_then(|account| account.server_time(now.ticks));
        known.unwrap_or(now.unix)
    }

    /// Whether there is something to send, and not too much of it.
    pub(crate) fn can_send(&self, room: &Room) -> bool {
        let Some(talk) = self.talk(room) else {
            return false;
        };
        let slot = self.slot(room);
        match check(talk.draft(&slot)) {
            // With files, a message needs no words.
            Err(Unsendable::Empty) => match &slot {
                Slot::Edit(message) => {
                    let lines = [line(talk, room), Some(talk.messages())];
                    lines.into_iter().flatten().any(|line| {
                        let row = line.position(message).and_then(|at| line.row(at));
                        row.is_some_and(|row| !row.message.attachments.is_empty())
                    })
                }
                _ => {
                    let talks = self.rooms.talks(room.account);
                    talks.is_some_and(|talks| !talks.added(&room.channel, &slot).is_empty())
                }
            },
            checked => checked.is_ok(),
        }
    }

    fn field(&self, room: &Room, now: Now) -> Option<Field> {
        let talk = self.talk(room)?;
        let slot = self.slot(room);
        let text = talk.draft(&slot);
        let has = self.written.get(room);
        let is_there = has.is_some_and(|(own, written)| *own == slot && written == text);
        let is_edit = matches!(slot, Slot::Edit(_));
        let quoted = talk.quoted(&slot).map(|message| {
            let lists = self.lists(room);
            let author = lists.map_or("…", |lists| lists.called(&message.author));
            let text = message.body.as_deref().unwrap_or_default();
            format!("Replying to {author}: {text}")
        });
        let cue = if is_edit {
            Some("Editing your message".to_owned())
        } else if talk.awaits_quote(&slot) {
            Some("Replying to an earlier message".to_owned())
        } else {
            quoted
        };
        let root = room.thread.as_ref().and_then(|root| talk.thread(root));
        let root = root.and_then(|thread| thread.root.as_ref());
        let refused = self.rights(room, now, |rights| match root {
            Some(root) => rights.reply(root).err(),
            None => rights.send().err(),
        });
        let refusal = if talk.is_closed() {
            Some(GONE.to_owned())
        } else {
            refused
                .flatten()
                .filter(|_| !is_edit)
                .map(|why| why.message().to_owned())
        };
        let added = self.rooms.talks(room.account)?;
        let added = added.added(&room.channel, &slot);
        let may_attach = self.rights(room, now, |rights| rights.attach().is_ok());
        Some(Field {
            files: files::going(&self.coming, room.account, &added),
            may_attach: !is_edit && refusal.is_none() && may_attach == Some(true),
            fill: (!is_there).then(|| text.to_owned()),
            cue,
            is_edit,
            refusal,
            problem: self.problems.get(room).cloned(),
            can_send: self.can_send(room),
            caret: self.carets.get(room).copied().filter(|_| !is_there),
            offers: self.offers(room, now),
            also: self.also_there(room, now),
        })
    }

    pub fn said(&self, room: &Room, at: usize) -> Option<Said> {
        let account = self.accounts.account(room.account)?;
        let (lists, me) = (&account.lists, &account.kept.user);
        let talks = self.rooms.talks(room.account)?;
        let may_react = |message: &Message| {
            self.rights(room, self.now, |rights| rights.react(message).is_ok()) == Some(true)
        };
        let mut said = said(lists, me, talks, self.talk(room)?, room, at, may_react)?;
        if said.state != State::Here {
            let going = talks.waits_for(&said.message);
            said.going = files::going(&self.coming, room.account, &going);
            return Some(said);
        }
        if said.text != Text::Deleted {
            said.cards = self.cards(room.account, &said.message);
        }
        for file in &mut said.files {
            file.plays = self.how_it_plays(room.account, &file.id, file.kind);
        }
        let row = line(self.talk(room)?, room).and_then(|line| line.row(at));
        if let Some(row) = row {
            let author = &row.message.author;
            said.ink = self.ink(room.account, author);
            if !said.joined {
                said.face = self.face(room.account, author);
            }
        }
        Some(said)
    }

    /// The field has this text now, because someone typed it or because of [`Field::fill`].
    pub fn write(&mut self, room: &Room, text: String, now: Now) -> Vec<Do> {
        if self.is_leaving(room.account) {
            return vec![];
        }
        let slot = self.slot(room);
        if self.talk(room).is_none_or(|talk| talk.draft(&slot) != text) {
            // They aren't done with it yet.
            self.sending.remove(room);
        }
        self.written
            .insert(room.clone(), (slot.clone(), text.clone()));
        // The field gets the emoji and the caret, because this isn't what it has.
        let text = self.with_emoji(room, &slot, &text).unwrap_or(text);
        let long = check(&text).err();
        match long.and_then(problem) {
            Some(problem) => self.problems.insert(room.clone(), problem),
            None => self.problems.remove(room),
        };
        self.with(room, now, |talk, now| talk.typed(slot, text, now))
    }

    /// What would go if somebody sent it now.
    pub(crate) fn wanted_now(&self, room: &Room, now: Now) -> Option<Wanted> {
        let (talk, slot) = (self.talk(room)?, self.slot(room));
        Some(Wanted {
            text: talk.draft(&slot).to_owned(),
            replies_to: talk.quoted(&slot).map(|message| message.id.clone()),
            awaits_quote: talk.awaits_quote(&slot),
            also: self.also_there(room, now) == Some(true),
            slot,
        })
    }

    /// The button beside the field.
    pub fn send(&mut self, room: &Room, now: Now) -> Vec<Do> {
        if self.is_leaving(room.account) {
            return vec![];
        }
        self.notice = None;
        let slot = self.slot(room);
        if let Slot::Edit(message) = &slot {
            return self.save(room, message.clone(), now);
        }
        self.sending.remove(room);
        if let Some(file) = self.question(room) {
            let wanted = self.wanted_now(room, now);
            self.sending.extend(wanted.map(|own| (room.clone(), own)));
            self.hints.push(Hint::Ask(room.clone(), file));
            return vec![];
        }
        let everyone = self.may_call_everyone(room, now);
        let names = self
            .lists(room)
            .map(|lists| nameable(lists, None, everyone))
            .unwrap_or_default();
        let Some(id) = self.accounts.new_id() else {
            self.tell(NO_CHANCE);
            return vec![];
        };
        let also = self.also_there(room, now) == Some(true);
        let copy = if also { self.accounts.new_id() } else { None };
        let mut why = None;
        self.carets.remove(room);
        let out = self.with(room, now, |talk, now| {
            talk.send(&slot, id, copy, &names, now)
                .unwrap_or_else(|unsendable| {
                    why = Some(unsendable);
                    Out::default()
                })
        });
        if why.is_none() {
            // It is a choice for one reply.
            self.also.remove(room);
            self.hints.push(Hint::Tick);
        }
        self.explain(room, why);
        out
    }

    /// Whether this person can react to a message that is still here.
    pub(crate) fn may_react(&self, room: &Room, message: &Id, now: Now) -> bool {
        let found = self.talk(room).and_then(|talk| find(talk, room, message));
        let may = |found: &Message| self.rights(room, now, |rights| rights.react(found).is_ok());
        found.and_then(may) == Some(true)
    }

    pub(crate) fn has_reacted(&self, room: &Room, message: &Id, emoji: &str) -> bool {
        let found = self.talk(room).and_then(|talk| find(talk, room, message));
        let mut reactions = found.iter().flat_map(|found| &found.reactions);
        reactions.any(|one| one.mine && one.emoji == emoji)
    }

    pub(crate) fn may_call_everyone(&self, room: &Room, now: Now) -> bool {
        let in_thread = room.thread.is_some();
        self.rights(room, now, |rights| rights.mention_everyone(in_thread)) == Some(true)
    }

    fn save(&mut self, room: &Room, message: Id, now: Now) -> Vec<Do> {
        let mut why = None;
        let out = self.with(room, now, |talk, now| {
            talk.save_edit(&message, now).unwrap_or_else(|unsendable| {
                why = Some(unsendable);
                Out::default()
            })
        });
        if why.is_none() {
            self.editing.remove(room);
            self.carets.remove(room);
        }
        self.explain(room, why);
        out
    }

    fn explain(&mut self, room: &Room, why: Option<Unsendable>) {
        let said = why.map(|why| problem(why).unwrap_or_else(|| "Write a message first".into()));
        if let Some(said) = said {
            self.hints.push(Hint::Say(said));
        } else {
            self.problems.remove(room);
        }
    }

    /// The row with this ID is the last whose end is in view. Call it whenever that is
    /// another one, and with nothing when nobody sees the list.
    pub fn look(&mut self, room: &Room, last: Option<i64>, now: Now) -> Vec<Do> {
        if !self.is_open(room) {
            return vec![];
        }
        // What waits to be sent comes after every message.
        let last = last.and_then(|id| {
            let line = line(self.talk(room)?, room)?;
            if id < 0 {
                line.last().map(|last| last.seq)
            } else {
                Some(id)
            }
        });
        self.seen = Some(room.clone());
        match last {
            Some(last) => self.lasts.insert(room.clone(), last),
            None => self.lasts.remove(room),
        };
        let (view, place) = (room.view(), room.place());
        self.with(room, now, |talk, now| talk.look(view, place, last, now))
    }

    /// Whether someone has this room in front of them.
    fn is_open(&self, room: &Room) -> bool {
        let is_top = self.panes.top().and_then(Pane::room) == Some(room);
        is_top && self.is_shown && self.accounts.enter().is_none()
    }

    /// Whether [`Client::look`] is due although the list hasn't moved, such as after the
    /// app was away.
    pub fn wants_look(&self, room: &Room) -> bool {
        self.is_open(room) && self.seen.as_ref() != Some(room)
    }

    /// Someone goes away from the messages, and may come back. `top` is the first row in
    /// view, and how much of it is above the list. Nothing means the end of the list.
    pub fn leave_reading(&mut self, room: &Room, top: Option<(i64, f32)>) {
        if self.shown.contains(room) {
            self.readings.insert(room.clone(), top);
        }
    }

    /// Where to begin: where someone was, or else at the first unread message.
    pub fn reading(&self, room: &Room) -> Option<(i64, f32)> {
        if let Some(place) = self.readings.get(room) {
            return *place;
        }
        let line = line(self.talk(room)?, room)?;
        let mut rows = (0..line.len()).filter_map(|at| line.row(at));
        let fresh = rows.find(|row| row.fresh)?;
        Some((fresh.message.seq, 0.))
    }

    /// Nobody sees this room any more.
    pub(crate) fn leave(&mut self, room: &Room, now: Now) -> Vec<Do> {
        let view = room.view();
        self.with(room, now, |talk, now| talk.hide(view, now))
    }

    /// Android asks whether to look for older rows. False once there are none.
    pub fn has_older(&self, room: &Room) -> bool {
        let line = self.talk(room).and_then(|talk| line(talk, room));
        line.is_some_and(Line::has_older)
    }

    pub fn has_newer(&self, room: &Room) -> bool {
        let line = self.talk(room).and_then(|talk| line(talk, room));
        line.is_some_and(Line::has_newer)
    }

    pub fn near_start(&mut self, room: &Room, now: Now) -> Vec<Do> {
        self.with(room, now, |talk, now| talk.near_start(&room.place(), now))
    }

    pub fn near_end(&mut self, room: &Room, now: Now) -> Vec<Do> {
        self.with(room, now, |talk, now| talk.near_end(&room.place(), now))
    }

    /// The field is for a new message again. What was changed so far stays, and is there when
    /// somebody goes on with that edit.
    pub(crate) fn leave_edit(&mut self, room: &Room) {
        if self.editing.remove(room).is_some() {
            self.problems.remove(room);
            self.carets.remove(room);
        }
    }

    /// The reply or the edit is given up.
    pub fn cancel(&mut self, room: &Room, now: Now) -> Vec<Do> {
        self.sending.remove(room);
        self.problems.remove(room);
        self.carets.remove(room);
        match self.editing.remove(room) {
            Some(message) => self.with(room, now, |talk, now| talk.cancel_edit(&message, now)),
            None => self.with(room, now, |talk, now| talk.quote(room.slot(), None, now)),
        }
    }

    /// A tap on a message, or in the list of what to do with it.
    pub(crate) fn does(&mut self, room: &Room, message: &Id, does: &Does, now: Now) -> Vec<Do> {
        // Whatever was open to choose from is done with.
        if *does != Does::Choose {
            while matches!(self.panes.top(), Some(Pane::Message(..) | Pane::Delete(..))) {
                self.panes.back();
            }
        }
        let id = message.clone();
        match does {
            Does::Choose => {
                let pane = Pane::Message(room.clone(), id);
                self.panes.push(room.account, pane);
                vec![]
            }
            Does::Reply => {
                self.sending.remove(room);
                self.leave_edit(room);
                self.hints.push(Hint::Write(room.clone()));
                self.with(room, now, |talk, now| {
                    talk.quote(room.slot(), Some(&id), now)
                })
            }
            Does::Thread => {
                let thread = Room {
                    thread: Some(id),
                    ..room.clone()
                };
                self.panes.push(room.account, Pane::Room(thread));
                vec![]
            }
            Does::GoTo(quoted) => {
                let quoted = quoted.clone();
                self.with(room, now, |talk, now| talk.go_to(quoted, now))
            }
            Does::React(emoji, on) => {
                let (sign, on) = (emoji.clone(), *on);
                self.hints.push(Hint::Tick);
                let mut out = self.with(room, now, |talk, now| talk.react(id, sign, on, now));
                if on {
                    out.extend(self.used_emoji(room.account, emoji, now));
                }
                out
            }
            Does::PickEmoji => {
                self.open_picker(room, message);
                vec![]
            }
            Does::Copy => {
                let text = self.body(room, message);
                self.hints.extend(text.map(Hint::Copy));
                vec![]
            }
            Does::Open(address) => {
                self.open_address(address);
                vec![]
            }
            Does::Follow(tap) => self.decide(tap, &Typed::default(), now),
            Does::ShowLink(url, shows) => self.turn_link(room.account, message, url, *shows),
            Does::Visit(channel) => {
                let other = Room {
                    account: room.account,
                    channel: channel.clone(),
                    thread: None,
                };
                self.panes.push(room.account, Pane::Room(other));
                vec![]
            }
            Does::OpenFile(file) => {
                let pane = Pane::File(room.account, file.clone());
                self.panes.push(room.account, pane);
                vec![]
            }
            Does::Without(file) => {
                self.coming.fetched.remove(&(room.account, *file));
                let accounts = &mut self.accounts;
                let remove = |talks: &mut Talks| talks.remove(accounts, *file, now);
                self.rooms.act(room.account, now, remove)
            }
            Does::Anyway(file) => self.send_anyway(room.account, *file, now),
            Does::Edit => {
                self.sending.remove(room);
                self.editing.insert(room.clone(), message.clone());
                self.carets.remove(room);
                self.hints.push(Hint::Write(room.clone()));
                self.with(room, now, |talk, now| talk.start_edit(&id, now))
            }
            Does::Pin(pinned) => {
                let pinned = *pinned;
                self.with(room, now, |talk, now| talk.pin(id, pinned, now))
            }
            Does::Delete => {
                let pane = Pane::Delete(room.clone(), id);
                self.panes.push(room.account, pane);
                vec![]
            }
            Does::Retry => {
                let Some(new) = self.accounts.new_id() else {
                    self.tell(NO_CHANCE);
                    return vec![];
                };
                let accounts = &mut self.accounts;
                let retry = |talks: &mut Talks| talks.retry(accounts, id, new, now);
                self.rooms.act(room.account, now, retry)
            }
            Does::Discard => {
                let accounts = &mut self.accounts;
                let discard = |talks: &mut Talks| talks.discard(accounts, id, now);
                self.rooms.act(room.account, now, discard)
            }
        }
    }

    pub(crate) fn delete(&mut self, room: &Room, message: Id, now: Now) -> Vec<Do> {
        self.with(room, now, |talk, now| talk.delete(message, now))
    }

    fn body(&self, room: &Room, message: &Id) -> Option<String> {
        let (talk, place) = (self.talk(room)?, room.place());
        let mut unsent = talk.unsent(&place);
        if let Some(own) = unsent.find(|own| own.id == *message) {
            return Some(own.message.body.clone());
        }
        find(talk, room, message)?.body.clone()
    }

    /// Everything that someone can do with a message, as a list.
    pub(crate) fn choices(&self, room: &Room, message: &Id, now: Now) -> View {
        let mut rows = vec![];
        let mut add = |title: String, does: Does, spoken: &'static str| {
            rows.push(Row {
                id: rows.len() as i64,
                title,
                detail: String::new(),
                at: None,
                is_heading: false,
                badge: None,
                tap: Some((Action::Message(room.clone(), message.clone(), does), spoken)),
                ..Row::default()
            });
        };
        let (talk, place) = (self.talk(room), room.place());
        let waits = talk.and_then(|talk| {
            let mut unsent = talk.unsent(&place);
            unsent.find(|own| own.id == *message)
        });
        let found = talk.and_then(|talk| find(talk, room, message));
        let mut status = None;
        if let Some(unsent) = waits {
            status.clone_from(&unsent.failed);
            if unsent.failed.is_some() {
                add("Try again".into(), Does::Retry, "Send");
            }
            let going = self.rooms.talks(room.account);
            let going = going.map(|talks| talks.waits_for(message));
            let going = files::going(&self.coming, room.account, &going.unwrap_or_default());
            for file in going.iter().filter(|file| file.question.is_some()) {
                // Its message was sent before anyone knew that it needs an answer.
                status = file.question.map(str::to_owned);
                add(
                    format!("Send {} anyway", file.name),
                    Does::Anyway(file.file),
                    "Send",
                );
                let title = format!("Send without {}", file.name);
                add(title, Does::Without(file.file), "Send");
            }
            if unsent.failed.is_some() {
                for file in going {
                    if file.is_stuck {
                        let title = format!("Send without {}", file.name);
                        add(title, Does::Without(file.file), "Send");
                    }
                }
                add("Discard".into(), Does::Discard, "Discard");
            }
            add("Copy text".into(), Does::Copy, "Copy");
        } else if let Some(found) = found {
            for link in found.body.iter().flat_map(|body| text::links(body)) {
                add(format!("Open {link}"), Does::Open(link), "Open");
            }
            let cards = found.deleted_at.is_none();
            let cards = cards.then(|| self.cards(room.account, message));
            for card in cards.unwrap_or_default() {
                add(
                    format!("Open “{}”", card.title),
                    Does::Follow(Box::new(card.tap)),
                    "Open",
                );
            }
            // Only those that this person can see have a name here.
            let named = found.mentions.channels.iter();
            let named = named.filter(|id| found.deleted_at.is_none() && **id != room.channel);
            let lists = self.lists(room);
            for channel in named.filter_map(|id| lists?.channel(id)) {
                let title = format!(
                    "Open #{}",
                    lists.map_or_else(String::new, |own| own.title(channel))
                );
                add(title, Does::Visit(channel.id.clone()), "Open");
            }
            let talks = self.rooms.talks(room.account);
            for id in found
                .attachments
                .iter()
                .filter(|_| found.deleted_at.is_none())
            {
                let file = File::new(id, talks.map_or(About::Gone, |talks| talks.file(id)));
                if file.kind.is_some() {
                    let title = format!("Open {}", file.name);
                    add(title, Does::OpenFile(id.clone()), "Open");
                }
            }
            let may = |ask: fn(&Rights<'_>, &Message) -> bool| {
                self.rights(room, now, |rights| ask(&rights, found)) == Some(true)
            };
            if may(|rights, _| rights.send().is_ok()) {
                add("Reply".into(), Does::Reply, "Reply");
            }
            if room.thread.is_none()
                && (found.replies.is_some() || may(|rights, found| rights.reply(found).is_ok()))
            {
                add("Open thread".into(), Does::Thread, "Open");
            }
            let quoted = found.reply_to.as_ref();
            let quoted = quoted.filter(|to| found.deleted_at.is_none() && to.excerpt.is_some());
            if let Some(to) = quoted {
                let title = "Go to the message it replies to";
                add(title.into(), Does::GoTo(to.id.clone()), "Open");
            }
            if may(|rights, found| rights.react(found).is_ok()) {
                let talks = self.rooms.talks(room.account);
                let quick = talks.map(|talks| talks.recent().quick(QUICK));
                let quick = quick.unwrap_or_default();
                let mine: Vec<&str> = found
                    .reactions
                    .iter()
                    .filter(|one| one.mine)
                    .map(|one| one.emoji.as_str())
                    .collect();
                for emoji in &mine {
                    let title = format!("Take back {emoji}");
                    add(title, Does::React((*emoji).into(), false), "React");
                }
                for (emoji, _) in quick.iter().filter(|(emoji, _)| !mine.contains(emoji)) {
                    let title = format!("React with {emoji}");
                    add(title, Does::React((*emoji).into(), true), "React");
                }
                add("More emojis…".into(), Does::PickEmoji, "Open");
            }
            if found.body.is_some() {
                add("Copy text".into(), Does::Copy, "Copy");
            }
            let own = self.accounts.account(room.account);
            let is_own = own.is_some_and(|own| own.kept.user == found.author);
            if is_own && may(|rights, found| rights.edit(found).is_ok()) {
                add("Edit".into(), Does::Edit, "Edit");
            }
            if is_own && found.deleted_at.is_none() {
                for link in self.link_choices(room.account, message) {
                    let spoken = if link.is_shown { "Hide" } else { "Show" };
                    let does = Does::ShowLink(link.url, !link.is_shown);
                    add(link.words, does, spoken);
                }
            }
            if may(|rights, found| rights.pin(found).is_ok()) {
                let pin = found.pinned_at.is_none();
                let title = if pin { "Pin" } else { "Unpin" };
                add(title.into(), Does::Pin(pin), "Change");
            }
            if may(|rights, found| rights.delete(found).is_ok()) {
                add("Delete".into(), Does::Delete, "Delete");
            }
        } else {
            status = Some("This message isn’t here any more.".into());
        }
        if rows.is_empty() && status.is_none() {
            status = Some("There is nothing that you can do with this message.".into());
        }
        View {
            shape: Shape {
                title: "Message".into(),
                text: None,
                fields: vec![],
                buttons: vec![],
                goes_back: true,
                is_list: true,
                spot: None,
                ..Shape::default()
            },
            status,
            busy: false,
            rows,
        }
    }

    /// The frame of a room. Its rows and its field are in [`Client::board`].
    pub(crate) fn room(&self, room: &Room, notice: Option<String>, status: Option<String>) -> View {
        let lists = self.lists(room);
        let channel = lists.and_then(|lists| Some((lists, lists.channel(&room.channel)?)));
        let title = channel.map_or_else(|| "…".into(), |(lists, channel)| lists.title(channel));
        let talk = self.talk(room);
        let line = talk.and_then(|talk| line(talk, room));
        let thread = room.thread.as_ref();
        let thread = thread.and_then(|root| talk?.thread(root));
        let own = if talk.is_some_and(Conversation::is_closed) {
            Some(GONE.to_owned())
        } else if let Some(problem) = thread.and_then(|thread| thread.problem.clone()) {
            Some(problem)
        } else if !line.is_some_and(Line::is_loaded) {
            Some("Loading…".to_owned())
        } else if talk.is_some_and(Conversation::is_delayed) {
            Some("New messages take longer than usual.".to_owned())
        } else if line.is_some_and(Line::is_empty) {
            Some("No messages yet.".to_owned())
        } else {
            None
        };
        View {
            shape: Shape {
                title: if room.thread.is_some() {
                    format!("Thread in {title}")
                } else {
                    title
                },
                text: None,
                fields: vec![],
                buttons: if room.thread.is_none() {
                    let call = self.call_button(room.account, &room.channel);
                    let more = channels::menu_of(room.account, &room.channel);
                    let more = channel.map(|_| Button::other(more, "More"));
                    call.into_iter().chain(more).collect()
                } else {
                    // Before the thread is here, nobody knows which of the two it is.
                    let known = thread.filter(|thread| thread.line.is_loaded());
                    let follow = known.map(|thread| {
                        let words = if thread.following {
                            "Unfollow"
                        } else {
                            "Follow"
                        };
                        Button::other(Action::Follow(room.clone(), !thread.following), words)
                    });
                    follow.into_iter().collect()
                },
                goes_back: true,
                is_list: true,
                spot: None,
                room: Some(room.clone()),
                ..Shape::default()
            },
            status: notice.or(status).or(own),
            busy: false,
            rows: vec![],
        }
    }
}

/// Asks before something is gone for everyone.
pub(crate) fn deleting() -> View {
    form(
        "Delete this message?",
        "Its text, files and reactions are gone for everyone.".into(),
        vec![
            Button::danger(Action::Continue, "Delete"),
            Button::other(Action::Back, "Cancel"),
        ],
    )
}

/// Words that nobody received. This is the only place where they still are.
pub(crate) fn rescued(words: &str) -> View {
    form(
        "What you wrote",
        format!("You can’t open the place any more where you wrote this:\n\n{words}"),
        vec![
            Button::main(Action::CopyRescued, "Copy"),
            Button::other(Action::Back, "Discard"),
        ],
    )
}

fn form(title: &str, text: String, buttons: Vec<Button>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            text: Some(text),
            fields: vec![],
            buttons,
            goes_back: true,
            is_list: false,
            spot: None,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    }
}

fn find<'a>(talk: &'a Conversation, room: &Room, message: &Id) -> Option<&'a Message> {
    let line = line(talk, room)?;
    Some(line.row(line.position(message)?)?.message)
}

/// An empty field needs no words before someone wants to send it.
fn problem(why: Unsendable) -> Option<String> {
    match why {
        Unsendable::Empty => None,
        Unsendable::TooLong(1) => Some("This is one character too long.".into()),
        Unsendable::TooLong(over) => Some(format!("This is {over} characters too long.")),
    }
}
