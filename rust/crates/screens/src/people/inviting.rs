//! A link that lets others into the workspace. Everything else about invites is on the desktop.

use aulora_account::{Account, Do, Now};
use aulora_api::{
    Command,
    access::{CreateInvite, Expiry, InviteKind, Permission},
};
use aulora_settings::{NewInvite, Page, Revealed, Settings};

use super::{Act, action, listing, time};
use crate::{Client, Numbers, chat::Hint, rows::List, view::View};

const DAY: i64 = 24 * 60 * 60_000;

/// How long a link works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    Day,
    Week,
    /// Until someone revokes it.
    Ever,
}

const CHOICES: [(For, &str, &str); 3] = [
    (For::Day, "For 1 day", ""),
    (For::Week, "For 7 days", ""),
    (For::Ever, "Without an end", "Until someone revokes it"),
];

pub(super) fn view(
    account: &Account,
    numbers: &mut Numbers,
    settings: &Settings,
    now: Now,
) -> View {
    let (number, page) = (account.number, Page::Invites);
    let rights = settings.rights(account, now);
    let may = rights.and_then(|rights| rights.may(Permission::CreateInvites));
    let is_busy = settings.is_doing(&page, CreateInvite::NAME);
    let made = settings.revealed(&page);
    let made = made.filter(|made| matches!(made.what, Revealed::Invite));
    let link = made.and_then(|made| made.texts.first());
    let mut list = List::new(account, numbers, "invite".into());
    if let Some(link) = link {
        list.heading("Your link");
        let share = action(number, Act::ShareInvite);
        list.tap("share", "Share", link.expose(), share, "Share");
        let copy = action(number, Act::CopyInvite);
        list.tap("copy", "Copy", "", copy, "Copy");
    }
    if may.is_ok() && !is_busy {
        list.heading(if link.is_some() {
            "Make another one"
        } else {
            "Make a link"
        });
        for (time, label, detail) in CHOICES {
            let make = action(number, Act::Invite(time));
            list.tap(label, label, detail, make, "Make a link");
        }
    }
    let mut view = listing("Invite people", None, list);
    view.busy = is_busy;
    view.status = if let Err(why) = may {
        Some(why.message())
    } else if let Some(problem) = settings.problem(&page) {
        Some(problem.to_owned())
    } else if is_busy {
        Some("Making a link…".to_owned())
    } else if link.is_some() {
        Some("Copy or share it now. Nobody can show it again.".to_owned())
    } else {
        Some("Whoever has the link can join, as often as it is used.".to_owned())
    };
    view
}

impl Client {
    pub(super) fn invite(&mut self, account: u64, works: For, now: Now) -> Vec<Do> {
        let Some(own) = self.accounts.account(account) else {
            return vec![];
        };
        let new = NewInvite {
            kind: InviteKind::Link,
            code: None,
            max_uses: None,
            expires: match works {
                For::Day => Expiry::At(time(own, now) + DAY),
                For::Week => Expiry::Week,
                For::Ever => Expiry::Never,
            },
            email: None,
            note: None,
        };
        self.with_settings(account, now, |settings, accounts, now| {
            settings.invite(accounts, new, now)
        })
    }

    pub(super) fn hand_over_invite(&mut self, account: u64, shares: bool) -> Vec<Do> {
        let settings = self.sections.setting.of(account);
        let made = settings.and_then(|settings| settings.revealed(&Page::Invites));
        if let Some(link) = made.and_then(|made| made.texts.first()) {
            let link = link.expose().to_owned();
            let hint = if shares {
                Hint::Share(link)
            } else {
                Hint::Copy(link)
            };
            self.hints.push(hint);
        }
        vec![]
    }
}
