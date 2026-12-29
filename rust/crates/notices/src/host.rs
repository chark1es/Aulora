//! What the rules need of whoever holds the accounts. For the desktop and the phones that is
//! [`Accounts`]. A browser has its own connection and lists, and brings its own [`Host`].

use aulora_account::{Account, Accounts, Do, Lists, Now, Standing};
use aulora_api::{
    Command, Id, Query,
    access::{Channel, Me},
    chat::Unread,
};
use aulora_api_client::Reader;
use serde_json::Value;

/// All accounts of an app. A `&mut Accounts` is one by itself.
///
/// What it returns to do is carried out by the app, see [`Step::dos`](crate::Step::dos). A host
/// that does everything itself returns none, and never calls [`Notices`](crate::Notices) from
/// inside of one of these.
///
/// The rules rely on the order of the news: pass each on as
/// [`Told::News`](aulora_account::Told::News) in the order in which the connection heard it, also
/// the [`News::Ready`](aulora_api_client::News::Ready) after a snapshot.
pub trait Host {
    /// Everyone who is signed in.
    fn numbers(&self) -> Vec<u64>;
    fn account(&self, number: u64) -> Option<&dyn Known>;
    /// Asks a query by its name. Its answer comes back in
    /// [`Told::Answer`](aulora_account::Told::Answer), with this ticket.
    fn ask_by_name(
        &mut self,
        number: u64,
        name: &'static str,
        args: Value,
    ) -> Option<(u64, Vec<Do>)>;
    /// Asks for the names of these people, if they aren't known.
    fn ask_names(&mut self, number: u64, people: Vec<Id>) -> Vec<Do>;
    /// Follows a stream, which is then told as [`Told::News`](aulora_account::Told::News).
    /// `from` is the last event that is known, or nothing for a snapshot.
    fn follow(
        &mut self,
        number: u64,
        stream: &str,
        from: Option<i64>,
        now: Now,
    ) -> Option<(Reader, Vec<Do>)>;
    fn unfollow(&mut self, number: u64, reader: Reader, now: Now) -> Vec<Do>;
    /// Sends a command by its name. The news have what came of it, with this ID.
    fn change_by_name(
        &mut self,
        number: u64,
        name: &'static str,
        args: Value,
        now: Now,
    ) -> Option<(Id, Vec<Do>)>;
}

impl dyn Host + '_ {
    pub(crate) fn ask<Q: Query>(&mut self, number: u64, question: &Q) -> Option<(u64, Vec<Do>)> {
        let args = serde_json::to_value(question).ok()?;
        self.ask_by_name(number, Q::NAME, args)
    }

    pub(crate) fn change<C: Command>(
        &mut self,
        number: u64,
        command: &C,
        now: Now,
    ) -> Option<(Id, Vec<Do>)> {
        // Nobody hears of the size of one that goes by its name.
        const { assert!(!C::LARGE) };
        let args = serde_json::to_value(command).ok()?;
        self.change_by_name(number, C::NAME, args, now)
    }
}

/// What is known of one account.
pub trait Known {
    fn user(&self) -> &Id;
    /// The server's address without its scheme.
    fn host(&self) -> &str;
    /// Of the workspace, or the address.
    fn name(&self) -> &str;
    fn is_online(&self) -> bool;
    /// The server's time in Unix milliseconds. Nothing before it said it.
    fn server_time(&self, ticks: u64) -> Option<i64>;
    /// Nothing until it is known, and where this person may not read.
    fn unread(&self, channel: &Id) -> Option<&Unread>;
    fn lists(&self) -> &dyn Roster;
}

/// The channels and people of a workspace.
pub trait Roster {
    fn standing(&self) -> Standing;
    fn me(&self) -> Option<&Me>;
    fn channel(&self, id: &Id) -> Option<&Channel>;
    /// Every channel and conversation that this person sees.
    fn channels(&self) -> Box<dyn Iterator<Item = &Channel> + '_>;
    /// Whether they took it out of their list.
    fn is_hidden(&self, channel: &Id) -> bool;
    /// What to call a channel or a conversation.
    fn title(&self, channel: &Channel) -> String;
    /// What to call a person. It is `…` until their name is known, and also there for whoever
    /// has left.
    fn called(&self, person: &Id) -> &str;
    /// What others call a person, also this one. Nothing until it is known. Only an app with more
    /// than one account asks for it.
    fn name_of(&self, _person: &Id) -> Option<&str> {
        None
    }
    /// Another number whenever a name is another.
    fn renamed(&self) -> u64;
}

/// An account that waits for its person to sign in again counts as gone: nothing of it may be
/// shown, and nothing new comes. What the device has kept of it stays.
impl Host for Accounts {
    fn numbers(&self) -> Vec<u64> {
        self.signed_in().map(|account| account.number).collect()
    }

    fn account(&self, number: u64) -> Option<&dyn Known> {
        let account = Self::account(self, number)?;
        account.lapse().is_none().then_some(account as &dyn Known)
    }

    fn ask_by_name(
        &mut self,
        number: u64,
        name: &'static str,
        args: Value,
    ) -> Option<(u64, Vec<Do>)> {
        Self::ask_by_name(self, number, name, &args)
    }

    fn ask_names(&mut self, number: u64, people: Vec<Id>) -> Vec<Do> {
        Self::ask_names(self, number, people)
    }

    fn follow(
        &mut self,
        number: u64,
        stream: &str,
        from: Option<i64>,
        now: Now,
    ) -> Option<(Reader, Vec<Do>)> {
        Self::follow(self, number, stream, from, now)
    }

    fn unfollow(&mut self, number: u64, reader: Reader, now: Now) -> Vec<Do> {
        Self::unfollow(self, number, reader, now)
    }

    fn change_by_name(
        &mut self,
        number: u64,
        name: &'static str,
        args: Value,
        now: Now,
    ) -> Option<(Id, Vec<Do>)> {
        Self::change_by_name(self, number, name, args, now)
    }
}

impl Known for Account {
    fn user(&self) -> &Id {
        &self.kept.user
    }

    fn host(&self) -> &str {
        Self::host(self)
    }

    fn name(&self) -> &str {
        Self::name(self)
    }

    fn is_online(&self) -> bool {
        Self::is_online(self)
    }

    fn server_time(&self, ticks: u64) -> Option<i64> {
        Self::server_time(self, ticks)
    }

    fn unread(&self, channel: &Id) -> Option<&Unread> {
        Self::unread(self, channel)
    }

    fn lists(&self) -> &dyn Roster {
        &self.lists
    }
}

impl Roster for Lists {
    fn standing(&self) -> Standing {
        Self::standing(self)
    }

    fn me(&self) -> Option<&Me> {
        Self::me(self)
    }

    fn channel(&self, id: &Id) -> Option<&Channel> {
        Self::channel(self, id)
    }

    fn channels(&self) -> Box<dyn Iterator<Item = &Channel> + '_> {
        Box::new(Self::channels(self))
    }

    fn is_hidden(&self, channel: &Id) -> bool {
        Self::is_hidden(self, channel)
    }

    fn title(&self, channel: &Channel) -> String {
        Self::title(self, channel)
    }

    fn called(&self, person: &Id) -> &str {
        Self::called(self, person)
    }

    fn name_of(&self, person: &Id) -> Option<&str> {
        Self::name_of(self, person)
    }

    fn renamed(&self) -> u64 {
        Self::renamed(self)
    }
}
