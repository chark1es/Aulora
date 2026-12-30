//! What a screen shows, as plain data. There are two kinds: a form, and a list. An app draws
//! either one without knowing what it is about.

use aulora_api::{Id, people::Status};
use aulora_api_client::Secret;
use aulora_client_avatars::{self as avatars, Drawing};
use aulora_client_notices::{Cue, Place};
use aulora_drive::Take;

use crate::{
    account, arriving,
    asking::{Ask, Pick},
    board,
    calling::Act,
    channels,
    chat::{Does, Jump, Room},
    drive, notes,
    paper::Paper,
    people,
    pictures::{Key, What},
    prose::Prose,
    reacting::in_words,
    services, setting,
    text::Mark,
};

/// What a field is for. It decides the keyboard and what a password manager offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Address,
    Email,
    Password,
    /// For an account that someone makes.
    NewPassword,
    /// The one that someone has, beside the next one.
    CurrentPassword,
    /// The one that takes its place.
    ChangedPassword,
    Name,
    Code,
    Invite,
    /// From the installer of a new server.
    SetupToken,
    /// The name of a new workspace.
    Workspace,
    /// Above a list, which shows what [`Client::search`](crate::Client::search) finds.
    Search,
    /// The same for cards on every board.
    SearchCards,
    /// The same for notes.
    SearchNotes,
    /// The same for people. The keyboard waits for a tap, because the list is there without it.
    Find,
    /// The same for files.
    FindFile,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Address => "Server address",
            Self::Email => "Email",
            Self::Password | Self::NewPassword => "Password",
            Self::CurrentPassword => "Current password",
            Self::ChangedPassword => "New password",
            Self::Name => "Your name",
            Self::Code => "Code",
            Self::Invite => "Invite link or code",
            Self::SetupToken => "Setup token",
            Self::Workspace => "Name of the workspace",
            Self::Search => "Search messages",
            Self::SearchCards => "Search cards",
            Self::SearchNotes => "Search notes",
            Self::Find => "Find by name",
            Self::FindFile => "Find a file by name",
        }
    }

    /// What an iPhone shows in it while it is empty. It has to fit with the largest letters.
    pub fn hint(self) -> &'static str {
        match self {
            Self::FindFile => "Find a file",
            other => other.label(),
        }
    }

    /// Whether it stands above a list, which then shows what is found.
    pub fn is_search(self) -> bool {
        matches!(
            self,
            Self::Search | Self::SearchCards | Self::SearchNotes | Self::Find | Self::FindFile
        )
    }

    /// Whether the keyboard opens with the screen.
    pub fn opens_keyboard(self) -> bool {
        !matches!(self, Self::Find | Self::FindFile)
    }

    /// Whether nobody may read it over someone's shoulder.
    pub fn is_secret(self) -> bool {
        matches!(
            self,
            Self::Password | Self::NewPassword | Self::CurrentPassword | Self::ChangedPassword
        )
    }

    /// Whether the app may put it back into its field after a rotation.
    fn may_stay(self) -> bool {
        matches!(
            self,
            Self::Address | Self::Email | Self::Name | Self::Workspace
        )
    }
}

/// What someone can do on a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The main button of a form.
    Continue,
    Retry,
    Register,
    Forgot,
    Resend,
    Provider(String),
    Back,
    AddWorkspace,
    /// Goes to the list of workspaces and leaves everything open in this one.
    Switch,
    OpenWorkspace(u64),
    OpenAccount(u64),
    /// Also takes away an account whose session is over.
    SignOut(u64),
    /// Its session is over. Goes to its server, for the same person or another one.
    SignInAgain(u64),
    /// The workspace takes this account without an invite.
    Join,
    OpenChannel(u64, Id),
    OpenSearch(u64),
    /// Puts these words into the field of the search.
    SearchFor(u64, String),
    /// Shows everything of one kind that the search found, or all kinds again.
    SearchIn(u64, Option<Scope>),
    /// Forgets what someone searched for last.
    ForgetSearches(u64),
    /// Puts what another app shares into the field of this conversation.
    ShareIn(u64, Id),
    MoreResults(u64),
    /// A message with those around it: the channel, and then the message.
    OpenMessage(u64, Id, Id),
    Message(Room, Id, Does),
    /// A button that lies over the messages.
    Jump(Room, Jump),
    /// Saves a file of a message on the phone, by its account.
    SaveFile(u64, Id),
    /// Loads a film or a sound of a message or of Drive, and plays it.
    Play(u64, What),
    StopPlaying,
    /// Shows the film that plays as large as the window. The iPhone's player has that itself.
    Watch(u64, What),
    /// Opens the file of a message that was just saved in another app.
    OpenSaved(u64, Id),
    /// The pinned messages of a channel, and more of them.
    OpenPins(u64, Id),
    MorePins(u64, Id),
    /// Everybody who can read along in a conversation.
    OpenMembers(u64, Id),
    /// The threads that someone follows, and more of them.
    OpenThreads(u64),
    MoreThreads(u64),
    /// One of those: its channel, and then its first message.
    OpenThread(u64, Id, Id),
    /// Puts the thread that this room shows into the list of those that someone follows, or
    /// takes it out.
    Follow(Room, bool),
    /// Something in a call, or to come into one, by its account.
    Call(u64, Act),
    /// The screen of the call that someone is in.
    OpenCall(u64),
    /// The page with what someone chose for calls on this phone. It is opened in this account,
    /// and counts for all of them.
    OpenTuning(u64),
    /// What others made that is in the app.
    OpenLicences(u64),
    /// One of those, by its place in the list.
    OpenLicence(u64, usize),
    /// Something of a board, by its account.
    Board(u64, board::Act),
    /// Something of the notes, by its account.
    Notes(u64, notes::Act),
    /// Something of one's own account, or of this phone.
    Own(u64, account::Act),
    /// A button below the fields of a page of settings.
    Setting(u64, setting::Act),
    /// What someone wrote for something that they can't see any more.
    CopyRescued,
    /// Something about people, or about channels beside what is said in them.
    People(u64, people::Act),
    Channels(u64, channels::Act),
    /// Something about meetings, GitHub, or the accounts at other services.
    Services(u64, services::Act),
    /// Something about files.
    Drive(u64, drive::Act),
    /// Everything that waits for someone in a workspace.
    OpenForYou(u64),
    /// Where an entry of that leads, with its own ID. It is seen then.
    GoTo(u64, Place, String),
    /// Loads older threads there.
    OlderThreads(u64),
    /// Marks everything there as seen.
    SeeAll(u64),
    /// Brings the system's question about notices, or its settings if it can't ask again.
    AllowNotices,
    /// They don't want to be asked about notices in the list of channels.
    NoNotices,
    /// The system's settings for the notices of this app.
    OpenNoticeSettings,
    /// What is to wake this phone: the app with this name, or Google's services.
    WakeBy(Option<String>),
    /// Shows a notice of this kind, so that someone sees and hears what it is like.
    TryNotice(Cue),
    /// Asks before something happens, in the workspace of this account.
    Ask(u64, Box<Ask>),
    /// Lets someone choose one out of several there.
    Pick(u64, Box<Pick>),
    /// One of those, by its place.
    Chosen(usize),
    /// Something about coming to 2.0, in the workspace of this account if someone is in one.
    Arriving(Option<u64>, arriving::Does),
}

impl Action {
    /// The account in which this opens, writes or changes something. Nothing if it has none, or if
    /// somebody can still do it while they sign out there.
    pub(crate) fn works_in(&self) -> Option<u64> {
        match self {
            Self::OpenAccount(number)
            | Self::SignInAgain(number)
            | Self::OpenChannel(number, _)
            | Self::OpenSearch(number)
            | Self::SearchFor(number, _)
            | Self::SearchIn(number, _)
            | Self::ForgetSearches(number)
            | Self::ShareIn(number, _)
            | Self::MoreResults(number)
            | Self::OpenMessage(number, ..)
            | Self::SaveFile(number, _)
            | Self::Play(number, _)
            | Self::Watch(number, _)
            | Self::OpenSaved(number, _)
            | Self::OpenPins(number, _)
            | Self::MorePins(number, _)
            | Self::OpenMembers(number, _)
            | Self::OpenThreads(number)
            | Self::MoreThreads(number)
            | Self::OpenThread(number, ..)
            | Self::OpenCall(number)
            | Self::OpenTuning(number)
            | Self::OpenLicences(number)
            | Self::OpenLicence(number, _)
            | Self::Board(number, _)
            | Self::Notes(number, _)
            | Self::Own(number, _)
            | Self::Setting(number, _)
            | Self::People(number, _)
            | Self::Channels(number, _)
            | Self::Services(number, _)
            | Self::Drive(number, _)
            | Self::OpenForYou(number)
            | Self::GoTo(number, ..)
            | Self::OlderThreads(number)
            | Self::SeeAll(number)
            | Self::Ask(number, _)
            | Self::Pick(number, _) => Some(*number),
            Self::Call(number, act) => {
                let ends = matches!(act, Act::Leave | Act::Decline(_));
                (!ends).then_some(*number)
            }
            Self::Message(room, ..) | Self::Jump(room, _) | Self::Follow(room, _) => {
                Some(room.account)
            }
            Self::Arriving(number, _) => *number,
            _ => None,
        }
    }

    /// Whether a tap on this costs something that nobody can take back: it signs in, says yes to a
    /// question, lets somebody be heard or seen, or sends a file with the place where it was taken.
    /// So it counts only if people see what they press. Another app can lay its window over this
    /// one and let their touches through.
    pub fn is_costly(&self) -> bool {
        match self {
            Self::Continue | Self::Register | Self::Provider(_) | Self::Join => true,
            Self::Call(_, act) => act.is_costly(),
            Self::Message(_, _, does) => matches!(does, Does::Anyway(_)),
            Self::Board(_, act) => matches!(act, board::Act::Anyway(_)),
            Self::Drive(
                _,
                drive::Act::Answer(_, take) | drive::Act::Tell(_, take) | drive::Act::Hand(_, take),
            ) => *take != Take::Leave,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub action: Action,
    pub label: String,
    /// There is one at most, and it stands out. The keyboard can press it, so it is never the
    /// one that replaces what somebody else wrote.
    pub main: bool,
    /// It takes something away, or can't be undone. Red, and the keyboard never presses it.
    pub is_danger: bool,
}

impl Button {
    /// The same as [`Action::is_costly`], and for everything that is red.
    pub fn is_costly(&self) -> bool {
        self.is_danger || self.action.is_costly()
    }

    pub fn main(action: Action, label: impl Into<String>) -> Self {
        Self {
            action,
            label: label.into(),
            main: true,
            is_danger: false,
        }
    }

    pub fn danger(action: Action, label: impl Into<String>) -> Self {
        Self {
            is_danger: true,
            ..Self::other(action, label)
        }
    }

    pub fn other(action: Action, label: impl Into<String>) -> Self {
        Self {
            main: false,
            ..Self::main(action, label)
        }
    }
}

/// A list that someone comes back to where they were in it. The number is an account's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Spot {
    Workspaces,
    Channels(u64),
    Account(u64),
    Devices(u64),
    Notices(u64),
    Licences(u64),
    Search(u64),
    Members(u64),
    /// The members of one conversation.
    Inside(u64),
    Threads(u64),
    ForYou(u64),
    Meetings(u64),
    /// The meetings that are over.
    Past(u64),
    GitHub(u64),
    Repositories(u64),
    Calendar(u64),
    /// Where files are found, a list of them, and one that is open.
    Drive(u64),
    Files(u64),
    File(u64),
    /// Where something from another app goes.
    Sharing,
    /// Unsent messages of 1.x: this account's, or everybody's.
    Earlier(Option<u64>),
}

impl Spot {
    /// Whose list it is. Nothing for the one of all workspaces.
    pub fn account(self) -> Option<u64> {
        match self {
            Self::Workspaces | Self::Sharing => None,
            Self::Channels(number)
            | Self::Account(number)
            | Self::Devices(number)
            | Self::Notices(number)
            | Self::Licences(number)
            | Self::Search(number)
            | Self::Members(number)
            | Self::Inside(number)
            | Self::Threads(number)
            | Self::ForYou(number)
            | Self::Meetings(number)
            | Self::Past(number)
            | Self::GitHub(number)
            | Self::Repositories(number)
            | Self::Calendar(number)
            | Self::Drive(number)
            | Self::Files(number)
            | Self::File(number) => Some(number),
            Self::Earlier(number) => number,
        }
    }
}

/// What stays the same while a screen is open. Another shape is another screen, which
/// is built anew and read out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub title: String,
    pub text: Option<String>,
    pub fields: Vec<Kind>,
    pub buttons: Vec<Button>,
    pub goes_back: bool,
    pub is_list: bool,
    /// Only for a list.
    pub spot: Option<Spot>,
    /// The messages of this room, with a field below them. The app draws both from
    /// [`Client::board`](crate::Client::board), and `rows` is empty.
    pub room: Option<Room>,
    /// The app loads and draws this picture, by its account, and lets someone make it larger.
    pub picture: Option<(u64, What)>,
    /// The film or the sound of [`Client::track`](crate::Client::track) plays here. It is a form
    /// with a player above everything else.
    pub plays: Option<(u64, What)>,
    /// Only that film is here, as large as the window, with the player's controls over it.
    pub is_film: bool,
    /// Someone writes here, for this account. The app draws the fields and the buttons from
    /// [`Client::page`](crate::Client::page), and `rows` below them. `buttons` is empty.
    pub paper: Option<(u64, Paper)>,
    /// The columns of this board, by its account. The app draws them from
    /// [`Client::wall`](crate::Client::wall), and `rows` is empty.
    pub wall: Option<(u64, Id)>,
    /// A calendar of the phone that begins with this day, `2026-12-28`. The app hands the
    /// chosen day to [`Client::choose_day`](crate::Client::choose_day).
    pub day: Option<String>,
    /// A field for a search, and below it the emojis of [`Client::picker`](crate::Client::picker).
    pub emojis: bool,
    /// Another number once the client itself has put something into a field, such as from a link.
    /// It is another screen then, and its fields begin with
    /// [`Client::typed`](crate::Client::typed) again.
    pub filled: u64,
    /// The call that someone is in. The app draws it from [`Client::call`](crate::Client::call).
    pub call: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub shape: Shape,
    /// What is happening, or what went wrong. A screen reader reads each change.
    pub status: Option<String>,
    /// Something is on its way, so the buttons wait.
    pub busy: bool,
    /// Only a list has them, or a screen with a [`Shape::paper`].
    pub rows: Vec<Row>,
}

/// Every screen that is open, also those that another one covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    /// Adding a workspace, a choice where something from another app goes, or sign-ins that
    /// can't be opened. It lies on everything else.
    pub cover: Option<View>,
    pub workspaces: View,
    /// The workspace that is shown, by its account, with its screens from the bottom up.
    /// There is at least one. Without a workspace the list of them is on top.
    pub stack: Option<(u64, Vec<View>)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Stays the row's own while others come and go.
    pub id: i64,
    /// Empty for a paragraph of a longer text, which is in `detail`.
    pub title: String,
    pub detail: String,
    /// When it was, in Unix milliseconds. The app writes it as the phone does.
    pub at: Option<i64>,
    pub is_heading: bool,
    /// Something in it waits for this person.
    pub badge: Option<Badge>,
    /// What a tap does, and what a screen reader calls it.
    pub tap: Option<(Action, &'static str)>,
    /// What a long press does, and a button at the end of the row. Both apps only call it “More”,
    /// so it opens a menu or a question, and never does anything by itself.
    pub more: Option<Action>,
    /// Whether it is chosen, or ticked, if that can be said of it. The app draws it, and says
    /// it to a screen reader as the system does.
    pub check: Option<bool>,
    /// What `check` is, which only matters if there is one.
    pub sign: Sign,
    /// Someone or something, drawn before the title.
    pub face: Option<Face>,
    /// What a tap does takes something away, or can't be undone. Red, and the words say it too.
    pub is_danger: bool,
    /// A dot before the title, `#rrggbb`. Its name is in the words too.
    pub color: Option<String>,
    /// How far it is indented, because it belongs to a row above it.
    pub depth: u8,
    /// `detail` is a piece of a longer text, and looks like this.
    pub prose: Option<Prose>,
    /// A picture as wide as the list. Nobody sees the words then. They are for a screen reader.
    pub wide: Option<Wide>,
    /// It is a row of a table, and all of its words are in here.
    pub cells: Option<Cells>,
    /// How parts of `detail` look, such as the words that a search found. Only without `prose`,
    /// which has its own.
    pub marks: Vec<Mark>,
}

/// A picture as wide as the list, such as a page of a PDF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wide {
    pub account: u64,
    pub what: What,
    /// Width and height, in any unit, so that its row is as high before it is there.
    pub shape: (u32, u32),
}

impl Wide {
    /// How high it is with this width.
    pub fn height(&self, width: f64) -> f64 {
        let (wide, high) = self.shape;
        width * f64::from(high) / f64::from(wide.max(1))
    }

    /// The picture to load if it is this wide on the screen, in pixels.
    pub fn key(&self, width: i32) -> Key {
        let longest = self.height(f64::from(width)).max(f64::from(width));
        Key {
            account: self.account,
            what: self.what.clone(),
            side: longest as i32,
        }
    }
}

/// A row of a table. Its cells are beside each other, all of the same width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cells {
    /// Stands before the others, and needs little room. Nothing in a table that has none, and
    /// empty above the numbers of the others.
    pub number: Option<String>,
    pub all: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    /// What its column is called. Only a screen reader says it, because it is above.
    pub label: String,
    pub words: String,
    pub is_strong: bool,
    /// It stands at the end of its place, as numbers do.
    pub is_end: bool,
    /// There is more than these words, on a screen of its own.
    pub is_cut: bool,
}

impl Cells {
    pub(crate) fn is_cut(&self) -> bool {
        self.all.iter().any(|cell| cell.is_cut)
    }

    /// Whoever can't see the table hears the columns too, and nothing of an empty cell.
    pub fn spoken(&self) -> String {
        let number = self.number.as_ref().filter(|number| !number.is_empty());
        let number = number.map(|number| format!("Row {number}"));
        let filled = self.all.iter().filter(|cell| !cell.words.is_empty());
        let cells = filled.map(|cell| {
            if cell.label.is_empty() || cell.label == cell.words {
                cell.words.clone()
            } else {
                format!("{}: {}", cell.label, cell.words)
            }
        });
        number
            .into_iter()
            .chain(cells)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Row {
    /// What a screen reader says for the whole row. It is empty for a mere line between
    /// others, which it should pass over.
    pub fn spoken(&self) -> String {
        if let Some(prose) = &self.prose {
            return prose.spoken(&self.detail);
        }
        if let Some(cells) = &self.cells {
            return cells.spoken();
        }
        let waits = self.badge.as_ref().map(|badge| badge.spoken.as_str());
        let status = self.face.as_ref().and_then(Face::spoken);
        let filled = |text| Some(text).filter(|text: &&str| !text.is_empty());
        let title = match &self.tap {
            Some((Action::Message(_, _, Does::React(emoji, _)), _)) => {
                in_words(&self.title, &[emoji])
            }
            _ => self.title.clone(),
        };
        let parts = [filled(&title), status, waits, filled(&self.detail)];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// What a search can be narrowed to. Messages have no limit of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Conversations,
    People,
}

/// What a [`Row::check`] is. The row comes back with the other value after a tap, so the app
/// never turns it by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sign {
    /// It is ticked or not, and several can be.
    #[default]
    Tick,
    /// A switch at the end of the row. A tap anywhere on the row turns it.
    Switch,
    /// One out of several under the same heading, of which exactly one is chosen.
    One,
}

/// A person or a workspace, as a small picture. It says nothing to a screen reader by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Face {
    /// An uploaded picture, by its account.
    pub picture: Option<(u64, Id)>,
    /// What a generated picture is made from: the ID of a person, or a workspace's seed.
    pub seed: String,
    /// White, for as long as there is no picture: two letters at most.
    pub letters: String,
    /// Behind the letters, `#rrggbb`.
    pub color: String,
    /// A workspace has corners, and a person is round.
    pub is_square: bool,
    /// Whether they are there, as a dot at the edge. Its shape must tell it too, not only its
    /// color.
    pub status: Option<Status>,
}

impl Face {
    /// Dark enough for white letters on them.
    const COLORS: [&'static str; 8] = [
        "#8a4b2a", "#7a5a12", "#3f6b2e", "#1f6b63", "#2a5d8f", "#5a4fa0", "#8a3f7a", "#9a3b46",
    ];

    /// `id` decides the color, so that it stays when the name changes.
    pub fn new(id: &Id, name: &str) -> Self {
        let first = |word: &str| word.chars().find(|c| c.is_alphanumeric());
        let mut words = name.split_whitespace().filter_map(first);
        let ends = words.next().into_iter().chain(words.next_back());
        let sum = id.as_str().bytes().fold(0_usize, |sum, byte| {
            sum.wrapping_mul(31).wrapping_add(usize::from(byte))
        });
        Self {
            seed: id.as_str().into(),
            letters: ends.flat_map(char::to_uppercase).take(2).collect(),
            color: Self::COLORS[sum % Self::COLORS.len()].into(),
            ..Self::default()
        }
    }

    /// Beside something that they wrote. Whether they are there now says nothing about that, and
    /// would stand between their name and the words for whoever listens.
    pub(crate) fn of_author(self) -> Self {
        Self {
            status: None,
            ..self
        }
    }

    /// The generated picture, on `surface-3`. Draw it as long as there is no uploaded one.
    pub fn drawing(&self) -> Drawing {
        if self.is_square {
            avatars::drawing(&self.seed)
        } else {
            avatars::drawing(&avatars::person(&self.seed))
        }
    }

    /// The picture to load, with the longest side that the app draws, in pixels.
    pub fn key(&self, side: i32) -> Option<Key> {
        let (account, file) = self.picture.clone()?;
        Some(Key {
            account,
            // The server has no small one of these.
            what: What::message(&file),
            side,
        })
    }

    fn spoken(&self) -> Option<&'static str> {
        self.status.map(|status| match status {
            Status::Online => "online",
            Status::Idle => "idle",
            Status::Dnd => "do not disturb",
            Status::Offline => "offline",
        })
    }
}

/// How much waits in a row. The title of a row that has one stands out too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    /// How often someone meant this person. Nothing if there are only new messages, which
    /// are a dot.
    pub count: Option<String>,
    /// The same in words.
    pub spoken: String,
}

/// What the fields of a form hold. Any of it can be a password, so all of it is wiped
/// when it is dropped, and none of it is ever printed.
#[derive(Clone, Debug, Default)]
pub struct Typed(Vec<(Kind, Secret)>);

impl Typed {
    pub fn put(&mut self, kind: Kind, text: String) {
        self.0.retain(|(other, _)| *other != kind);
        self.0.push((kind, Secret::new(text)));
    }

    /// Empty for a field that isn't there.
    pub fn get(&self, kind: Kind) -> &str {
        let found = self.0.iter().find(|(other, _)| *other == kind);
        found.map_or("", |(_, text)| text.expose())
    }

    /// Takes what may stay from `newer`, and keeps what only this has.
    pub fn keep(&mut self, newer: &Self) {
        for (kind, text) in newer.0.iter().filter(|(kind, _)| kind.may_stay()) {
            self.put(*kind, text.expose().to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_cannot_be_taken_back_wants_a_clear_view() {
        let call = |act| Action::Call(1, act).is_costly();
        assert!(call(Act::Mute(false)) && !call(Act::Mute(true)));
        assert!(call(Act::Camera(true)) && !call(Act::Camera(false)));
        assert!(!call(Act::Leave) && !call(Act::Adjust));
        let answer = |take| Action::Drive(1, drive::Act::Answer(7, take)).is_costly();
        assert!(answer(Take::AsItIs) && answer(Take::Clean) && !answer(Take::Leave));
        // The way back out of a question stays open for everybody.
        assert!(Button::main(Action::Continue, "Delete").is_costly());
        assert!(!Button::other(Action::Back, "Cancel").is_costly());
        assert!(Button::danger(Action::Switch, "Remove").is_costly());
        assert!(!Action::OpenForYou(1).is_costly());
    }

    #[test]
    fn a_face_has_letters_and_a_color_that_stay() {
        let id = |text: &str| Id::new(text).unwrap();
        let face = |name: &str| Face::new(&id("u1"), name);
        assert_eq!(face("Mira Okafor Lind").letters, "ML");
        assert_eq!(face("theo").letters, "T");
        assert_eq!(face("(Ana) 7").letters, "A7");
        assert_eq!(face("🌲").letters, "");
        // It becomes two letters, and there is no room for a third.
        assert_eq!(face("ßa b").letters.chars().count(), 2);
        assert_eq!(face("Mira").color, face("Someone else").color);
        assert_eq!(face("Mira").key(40), None);
        let with = Face {
            picture: Some((1, id("p1"))),
            ..face("Mira")
        };
        assert_eq!(with.key(40).unwrap().side, 40);
    }

    #[test]
    fn whether_someone_is_there_is_said_and_not_only_drawn() {
        let row = Row {
            title: "Mira".into(),
            detail: "On holiday".into(),
            face: Some(Face {
                status: Some(Status::Dnd),
                ..Face::default()
            }),
            ..Row::default()
        };
        assert_eq!(row.spoken(), "Mira, do not disturb, On holiday");
    }

    #[test]
    fn a_password_is_neither_kept_nor_printed() {
        let mut typed = Typed::default();
        typed.put(Kind::Email, "mira@example.org".into());
        typed.put(Kind::Password, "hunter2".into());
        assert_eq!(typed.get(Kind::Password), "hunter2");
        assert!(!format!("{typed:?}").contains("hunter2"));
        let mut kept = Typed::default();
        kept.keep(&typed);
        assert_eq!(kept.get(Kind::Email), "mira@example.org");
        assert_eq!(kept.get(Kind::Password), "");
    }
}
