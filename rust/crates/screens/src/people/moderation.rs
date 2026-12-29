//! Timeouts, removing someone, and bans. `aulora-settings` knows who may do that to whom.

use aulora_account::{Account, Do, Now};
use aulora_api::{
    Command, Id,
    access::{Ban, BanUser, Bans, Kick, MemberView, Permission, Unban},
    people::GetProfile,
};
use aulora_settings::{Page, Settings, words};

use super::{Act, Desk, Pane, Text, action, listing, open, time};
use crate::{
    Client, Numbers,
    asking::{Ask, Choice, Pick},
    paper::Paper,
    rows::List,
    view::{Action, Shape, View},
};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

const TIMEOUTS: [(&str, i64); 5] = [
    ("1 minute", MINUTE),
    ("5 minutes", 5 * MINUTE),
    ("1 hour", HOUR),
    ("1 day", DAY),
    ("7 days", 7 * DAY),
];
const BANS: [(&str, Option<i64>); 6] = [
    ("1 minute", Some(MINUTE)),
    ("1 hour", Some(HOUR)),
    ("1 day", Some(DAY)),
    ("7 days", Some(7 * DAY)),
    ("30 days", Some(30 * DAY)),
    ("Until someone lifts it", None),
];

fn ask(account: u64, title: String, text: &str, word: &str, then: Act) -> Action {
    let ask = Ask {
        title,
        text: text.to_owned(),
        word: word.to_owned(),
        is_danger: true,
        then: action(account, then),
    };
    Action::Ask(account, Box::new(ask))
}

/// What this person may do to that member, at the end of their profile.
pub(super) fn offer(
    account: &Account,
    settings: &Settings,
    member: &MemberView,
    called: &str,
    now: Now,
    list: &mut List<'_>,
) {
    let Ok(rights) = settings.rights(account, now) else {
        return;
    };
    let (number, user) = (account.number, &member.user);
    let may = |permission: Permission| rights.moderate(permission, member).is_ok();
    let (pauses, kicks, bans) = (
        may(Permission::Timeout),
        may(Permission::Kick),
        may(Permission::Ban),
    );
    if !(pauses || kicks || bans) {
        return;
    }
    list.heading("Moderation");
    if pauses {
        let until = member.timeout_until;
        if let Some(until) = until.filter(|until| *until > time(account, now)) {
            let end = action(number, Act::TimeOut(user.clone(), None));
            let row = list.tap(
                "timeout",
                "End the timeout",
                "It ends by itself",
                end,
                "End",
            );
            row.at = Some(until);
        } else {
            let options = TIMEOUTS.iter().map(|(label, time)| {
                let then = Act::TimeOut(user.clone(), Some(*time));
                Choice::new(*label, false, action(number, then))
            });
            let pick = Pick {
                title: "Time out".to_owned(),
                text: Some(format!(
                    "{called} can read, and do nothing else until it ends."
                )),
                options: options.collect(),
            };
            let pick = Action::Pick(number, Box::new(pick));
            list.tap("timeout", "Time out", "", pick, "Choose for how long");
        }
    }
    if kicks {
        let ask = ask(
            number,
            format!("Remove {called}?"),
            &format!(
                "They lose access at once, and can come back with a new invite. {}",
                words::THEIRS_STOPS
            ),
            "Remove",
            Act::Kick(user.clone()),
        );
        let row = list.tap("kick", "Remove from the workspace", "", ask, "Remove");
        row.is_danger = true;
    }
    if bans {
        let to = open(number, Pane::Ban(user.clone()));
        list.tap("ban", "Ban", "", to, "Open").is_danger = true;
    }
}

pub(super) fn ban(account: &Account, numbers: &mut Numbers, desk: &Desk, user: &Id) -> View {
    let number = account.number;
    let person = desk.people.person(user).map(super::name);
    let called = person.unwrap_or_else(|| account.lists.called(user));
    let mut list = List::new(account, numbers, format!("ban {user}"));
    list.heading("Ban for");
    for (label, time) in BANS {
        let text = if time.is_some() {
            format!("They lose access at once, and can’t come back for {label}.")
        } else {
            "They lose access at once, and no invite lets them back in until someone lifts the ban."
                .to_owned()
        };
        let text = format!("{text} {}", words::THEIRS_STOPS);
        let then = Act::Ban(user.clone(), time);
        let ask = ask(number, format!("Ban {called}?"), &text, "Ban", then);
        list.tap(label, label, "", ask, "Ban").is_danger = true;
    }
    View {
        shape: Shape {
            title: format!("Ban {called}"),
            text: Some("Whoever can see the bans can read the reason.".to_owned()),
            goes_back: true,
            paper: Some((number, Paper::People(Text::Reason(user.clone())))),
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: list.rows,
    }
}

fn banned(account: &Account, one: &Ban) -> String {
    let mut parts = vec![];
    if let Some(reason) = one.reason.as_deref().map(str::trim) {
        parts.extend((!reason.is_empty()).then(|| reason.to_owned()));
    }
    if let Some(actor) = &one.actor {
        parts.push(format!("By {}", account.lists.called(actor)));
    }
    parts.push(if one.expires_at.is_some() {
        "Ends".to_owned()
    } else {
        "Until someone lifts it".to_owned()
    });
    parts.join(" · ")
}

pub(super) fn bans(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    settings: &Settings,
    now: Now,
) -> View {
    let number = account.number;
    let seen = settings.list(&Bans { before: None });
    let mut list = List::new(account, numbers, "bans".into());
    let may = settings.rights(account, now);
    let may = may.is_ok_and(|rights| rights.may(Permission::Ban).is_ok());
    for one in seen.value.into_iter().flatten() {
        // Nothing says any more who that was, and the ban still holds.
        let called = if one.deleted {
            "A deleted account"
        } else {
            account.lists.called(&one.user)
        };
        let row = list.row(&format!("ban {}", one.user), called, banned(account, one));
        row.at = one.expires_at;
        row.face = Some(super::face(account, &desk.people, &one.user, called));
        if may {
            let ask = Ask {
                title: format!("Lift the ban of {called}?"),
                text: "They can come back with an invite.".to_owned(),
                word: "Lift the ban".to_owned(),
                is_danger: false,
                then: action(number, Act::Unban(one.user.clone())),
            };
            row.tap = Some((Action::Ask(number, Box::new(ask)), "Lift the ban"));
        }
    }
    if seen.more {
        list.tap(
            "more",
            "Show more",
            "",
            action(number, Act::MoreBans),
            "Show",
        );
    }
    let is_empty = list.rows.is_empty();
    let mut view = listing("Bans", None, list);
    let problem = settings.problem(&Page::Bans).or(seen.problem);
    view.busy = settings.is_busy(&Page::Bans);
    view.status = if let Err(why) = settings.sees(account, &Page::Bans, now) {
        Some(why.message())
    } else if let Some(problem) = problem {
        Some(problem.to_owned())
    } else if seen.value.is_none() {
        Some("Loading…".to_owned())
    } else if seen.old {
        Some("You’re offline, so this list can be old.".to_owned())
    } else {
        is_empty.then(|| "Nobody is banned.".to_owned())
    };
    view
}

impl Client {
    /// Does something to a member, if this person still may.
    pub(super) fn moderate<C: Command>(
        &mut self,
        account: u64,
        permission: Permission,
        user: &Id,
        command: C,
        now: Now,
    ) -> Vec<Do> {
        let own = self.accounts.account(account);
        let desk = self.sections.people.of(account);
        let settings = self.sections.setting.of(account);
        let (Some(own), Some(desk), Some(settings)) = (own, desk, settings) else {
            return vec![];
        };
        let question = GetProfile { user: user.clone() };
        let found = settings.answer(&question).value;
        let person = desk.people.person(user);
        let person = person.or(found.map(|profile| &profile.person));
        let member = person.and_then(|person| person.member.as_ref());
        let may = settings.rights(own, now).and_then(|rights| match member {
            Some(member) => rights.moderate(permission, member),
            None => Err(aulora_settings::Why::Gone),
        });
        if let Err(why) = may {
            self.tell(&why.message());
            return vec![];
        }
        let page = Page::Person(user.clone());
        self.with_settings(account, now, |settings, accounts, now| {
            settings.change(accounts, &page, command, now)
        })
    }

    pub(super) fn kick(&mut self, account: u64, user: &Id, now: Now) -> Vec<Do> {
        let command = Kick { user: user.clone() };
        self.moderate(account, Permission::Kick, user, command, now)
    }

    pub(super) fn ban(
        &mut self,
        account: u64,
        user: &Id,
        duration_ms: Option<i64>,
        now: Now,
    ) -> Vec<Do> {
        let desk = self.sections.people.of(account);
        let reason = desk.and_then(|desk| desk.reasons.get(user));
        let reason = reason.map(|reason| reason.trim().to_owned());
        let command = BanUser {
            user: user.clone(),
            reason: reason.filter(|reason| !reason.is_empty()),
            duration_ms,
        };
        // Their profile below says what comes of it. The reason stays until they are gone.
        self.panes.cut_in(
            &account,
            |pane| matches!(pane, crate::Pane::People(Pane::Ban(own)) if own == user),
        );
        self.moderate(account, Permission::Ban, user, command, now)
    }

    pub(super) fn unban(&mut self, account: u64, user: &Id, now: Now) -> Vec<Do> {
        let command = Unban { user: user.clone() };
        self.with_settings(account, now, |settings, accounts, now| {
            settings.change(accounts, &Page::Bans, command, now)
        })
    }

    pub(super) fn more_bans(&mut self, account: u64, now: Now) -> Vec<Do> {
        self.with_settings(account, now, |settings, accounts, now| {
            settings.more(accounts, &Bans { before: None }, now)
        })
    }
}
