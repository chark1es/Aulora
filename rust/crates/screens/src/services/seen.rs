//! What the screens of services need to know, and what they have in common.

use std::rc::Rc;

use aulora_account::Account;
use aulora_api::{Failure, Id, calls::Call};
use aulora_client_connections::{
    day::{Date, Offset, local},
    words::as_of,
};
use aulora_connections::UNREADABLE;
use aulora_people::{People, name};

use super::{
    Act, action,
    desks::{Desk, WITHOUT},
};
use crate::{
    Numbers,
    alerts::Allowed,
    rows::List,
    view::{Action, Shape, Spot, View},
};

pub(super) struct Seen<'a> {
    pub account: &'a Account,
    pub desk: &'a Desk,
    pub people: &'a People,
    pub offset: Offset<'a>,
    /// The server's time.
    pub now: i64,
    /// Whether this person is in the call of this meeting.
    pub is_here: bool,
    /// The call of this meeting, if it has one that this person can see.
    pub call: Option<&'a Call>,
    /// Whether the system shows notices.
    pub allowed: Allowed,
    pub is_iphone: bool,
}

pub(super) fn listed(title: impl Into<String>, spot: Option<Spot>, list: List<'_>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            is_list: true,
            spot,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: list.rows,
    }
}

/// Stands there until it is known what the screen shows.
pub(super) fn unread(title: &str) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            ..Shape::default()
        },
        status: Some("Loading…".into()),
        busy: false,
        rows: vec![],
    }
}

impl<'a> Seen<'a> {
    /// In place of a form whose draft the phone can't read. Nothing if it can.
    pub fn unknown(&self, title: &str, draft: &str, numbers: &mut Numbers) -> Option<View> {
        if !self.desk.services.is_draft_unknown(draft) {
            return None;
        }
        let mut list = self.list(numbers, "unknown draft");
        let start = self.act(Act::StartWithout(draft.to_owned()));
        list.tap("without", WITHOUT, "", start, "Start");
        let mut view = listed(title, None, list);
        view.status = Some(UNREADABLE.into());
        Some(view)
    }

    pub fn list<'n>(&self, numbers: &'n mut Numbers, screen: impl Into<String>) -> List<'n>
    where
        'a: 'n,
    {
        List::new(self.account, numbers, screen.into())
    }

    pub fn act(&self, act: Act) -> Action {
        action(self.account.number, act)
    }

    /// What someone is called, as far as anything here knows.
    pub fn called(&self, user: &Id) -> &'a str {
        let known = self.people.person(user).map(name);
        known.unwrap_or_else(|| self.account.lists.called(user))
    }

    pub fn today(&self) -> Date {
        local(self.now, self.offset).0
    }

    /// Why something isn't here, or how old it is. Nothing if it is as new as it can be.
    pub fn old(
        &self,
        at: Option<i64>,
        is_loading: bool,
        problem: Option<&Failure>,
    ) -> Option<String> {
        let age = || at.map(|_| format!(" {}.", as_of(at, self.now, self.offset)));
        if let Some(problem) = problem {
            return Some(format!("{}{}", problem.message, age().unwrap_or_default()));
        }
        let services = &self.desk.services;
        if at.is_none() && services.is_reading() {
            return Some("Loading…".into());
        }
        if !services.is_online() {
            let age = age().unwrap_or_else(|| " This isn’t here yet.".into());
            return Some(format!("You’re offline.{age}"));
        }
        (is_loading && at.is_none()).then(|| "Loading…".into())
    }

    /// A text with Markdown as rows. The links in it can be opened, also from the row.
    pub fn text(&self, key: &str, text: &str, list: &mut List<'_>) {
        for (at, line) in self.desk.prose(text).iter().enumerate() {
            let links: Vec<String> = line.prose.links().into_iter().map(str::to_owned).collect();
            let row = list.line(&format!("{key} {at}"), line.clone());
            if !links.is_empty() {
                row.tap = Some((self.act(Act::Links(links)), "Open the link"));
            }
        }
    }
}

/// What was made of the texts on the open screens. They are drawn after every call.
pub(super) type Drawn = std::collections::BTreeMap<String, Rc<Vec<crate::prose::Line>>>;
