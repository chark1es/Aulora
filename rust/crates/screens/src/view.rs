//! What a screen shows, as plain data. There are two kinds: a form, and a list. An app draws
//! either one without knowing what it is about.

use aulora_api::Id;
use aulora_api_client::Secret;

use crate::{
    calling::Act,
    chat::{Does, Room},
    paper::Paper,
    prose::Prose,
    reacting::in_words,
};

/// What a field is for. It decides the keyboard and what a password manager offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Address,
    Email,
    Password,
    NewPassword,
    Name,
    Code,
    Invite,
    /// Above a list, which shows what [`Client::search`](crate::Client::search) finds.
    Search,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Address => "Server address",
            Self::Email => "Email",
            Self::Password | Self::NewPassword => "Password",
            Self::Name => "Your name",
            Self::Code => "Code",
            Self::Invite => "Invite link or code",
            Self::Search => "Search messages",
        }
    }

    /// Whether it stands above a list, which then shows what is found.
    pub fn is_search(self) -> bool {
        self == Self::Search
    }

    /// Whether the app may put it back into its field after a rotation.
    fn may_stay(self) -> bool {
        matches!(self, Self::Address | Self::Email | Self::Name)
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
    SignOut(u64),
    /// The workspace takes this account without an invite.
    Join,
    /// Asks first.
    EndSession(u64, String),
    OpenChannel(u64, Id),
    OpenSearch(u64),
    /// Puts what another app shares into the field of this conversation.
    ShareIn(u64, Id),
    MoreResults(u64),
    /// A message with those around it: the channel, and then the message.
    OpenMessage(u64, Id, Id),
    Message(Room, Id, Does),
    /// Saves a file of a message on the phone, by its account.
    SaveFile(u64, Id),
    /// Something in a call, or to come into one, by its account.
    Call(u64, Act),
    /// The screen of the call that someone is in.
    OpenCall(u64),
    /// What others made that is in the app.
    OpenLicences(u64),
    /// One of those, by its place in the list.
    OpenLicence(u64, usize),
    /// What someone wrote for a conversation that is gone.
    CopyRescued,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub action: Action,
    pub label: String,
    /// There is one at most, and it stands out.
    pub main: bool,
}

impl Button {
    pub fn main(action: Action, label: impl Into<String>) -> Self {
        Self {
            action,
            label: label.into(),
            main: true,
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
    Devices(u64),
    Licences(u64),
    Search(u64),
    /// Where something from another app goes.
    Sharing,
}

impl Spot {
    /// Whose list it is. Nothing for the one of all workspaces.
    pub fn account(self) -> Option<u64> {
        match self {
            Self::Workspaces | Self::Sharing => None,
            Self::Channels(number)
            | Self::Devices(number)
            | Self::Licences(number)
            | Self::Search(number) => Some(number),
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
    pub picture: Option<(u64, Id)>,
    /// Someone writes here, for this account. The app draws the fields and the buttons from
    /// [`Client::page`](crate::Client::page), and `rows` below them. `buttons` is empty.
    pub paper: Option<(u64, Paper)>,
    /// A field for a search, and below it the emojis of [`Client::picker`](crate::Client::picker).
    pub emojis: bool,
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
    /// What a long press does, and a button at the end of the row.
    pub more: Option<Action>,
    /// Whether it is chosen, or ticked, if that can be said of it. The app draws it, and says
    /// it to a screen reader as the system does.
    pub check: Option<bool>,
    /// A dot before the title, `#rrggbb`. Its name is in the words too.
    pub color: Option<String>,
    /// How far it is indented, because it belongs to a row above it.
    pub depth: u8,
    /// `detail` is a piece of a longer text, and looks like this.
    pub prose: Option<Prose>,
}

impl Row {
    /// What a screen reader says for the whole row. It is empty for a mere line between
    /// others, which it should pass over.
    pub fn spoken(&self) -> String {
        if let Some(prose) = &self.prose {
            return prose.spoken(&self.detail);
        }
        let waits = self.badge.as_ref().map(|badge| badge.spoken.as_str());
        let filled = |text| Some(text).filter(|text: &&str| !text.is_empty());
        let title = match &self.tap {
            Some((Action::Message(_, _, Does::React(emoji, _)), _)) => {
                in_words(&self.title, &[emoji])
            }
            _ => self.title.clone(),
        };
        let parts = [filled(&title), waits, filled(&self.detail)];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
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
