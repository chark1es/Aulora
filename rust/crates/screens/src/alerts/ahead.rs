//! Reminders of the events in someone's own calendar. The server tells people about meetings, and
//! nobody tells them about these. The phone's system shows them by itself, also while the app is
//! stopped, so it gets them beforehand, and others whenever something about them changes.

use aulora_account::{Now, Standing};
use aulora_api::connections::Service;
use aulora_client_connections::{
    calendar::Span,
    day::{DAY, MINUTE, local},
};
use aulora_client_notices::Notice;
use serde::{Deserialize, Serialize};

use super::{Alert, Alerts, Allowed};
use crate::{Client, lasting, people::time, services};

/// An iPhone keeps 64 for one app, and forgets the others.
const MOST: usize = 60;
/// The clock of the server is found out anew with each connection, and never quite the same.
const SAME: i64 = 5_000;
/// How long before its moment a system may show one already.
const EARLY: i64 = 10 * MINUTE;
/// How long one can still lie on the screen. The next start or sign-out takes it away.
const KEPT: i64 = 7 * DAY;

/// How late one may be if it is to come when the event begins.
const LATE: i64 = 5 * MINUTE;

/// One that the system has, as the phone keeps it. It doesn't say what the event is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Given {
    /// Whose it is, by a name that lasts.
    owner: String,
    /// By this phone's clock, as everywhere here.
    at: i64,
}

/// The first moment that has no room any more, if only so many can be given. Nothing if all can.
fn limit(mut moments: Vec<i64>, room: usize) -> Option<i64> {
    moments.sort_unstable();
    moments.get(room).copied()
}

/// What is known about the reminders of one account.
enum Ahead {
    /// Nobody may see any of them now, also none that was shown already.
    Over,
    /// All that are to come.
    There(Vec<(i64, Notice)>),
}

impl Client {
    /// Gives the system the reminders that it doesn't have, and takes back what isn't true now.
    pub(super) fn remind_ahead(&mut self, now: Now) {
        let (is_other, forgotten) = self.sections.services.reminds();
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        if !std::mem::take(&mut alerts.looks) && !is_other {
            return;
        }
        let accounts = self.accounts.all().iter();
        let accounts: Vec<(u64, String)> = accounts.map(|own| (own.number, lasting(own))).collect();
        let known = accounts.iter().filter_map(|(number, owner)| {
            let ahead = self.ahead(*number, now)?;
            Some((owner.clone(), ahead))
        });
        let mut known: Vec<_> = known.collect();
        let is_here = |owner: &str| accounts.iter().any(|(_, own)| own == owner);
        if let Some(alerts) = &mut self.alerts {
            alerts.leave_the_next(&mut known, now.unix);
            alerts.take_back(is_here, &known, &forgotten, now.unix);
            alerts.hand_over(known, now.unix);
        }
    }

    /// Nothing while something is missing that they depend on. Then the system keeps what it has.
    fn ahead(&self, number: u64, now: Now) -> Option<Ahead> {
        let account = self.accounts.account(number)?;
        // Whoever signs in again gets them back.
        if account.lapse().is_some() || account.lists.standing() == Standing::Outside {
            return Some(Ahead::Over);
        }
        let services = &self.sections.services.of(number)?.services;
        let links = services.links();
        links.all().get()?;
        if links.active(Service::GoogleCalendar).is_none() {
            return Some(Ahead::Over);
        }
        let notices = &self.alerts.as_ref()?.notices;
        match self.notices_allowed() {
            Allowed::Unknown => return None,
            Allowed::Yes => {}
            Allowed::NotAsked | Allowed::No => return Some(Ahead::There(vec![])),
        }
        let server = time(account, now);
        let calendar = services.calendar();
        calendar.events((server, server))?.get()?;
        if !notices.choices(number)?.is_known() {
            return None;
        }
        let offset = &self.zone.offset;
        let all = calendar.ahead(server).into_iter();
        let all = all.filter_map(|(then, entry)| {
            let at = then - server + now.unix;
            let route = services::route(&entry, offset);
            // Whoever reads it does so on that day.
            let words = entry.span.words(local(then, offset).0, offset);
            let said = (entry.title.as_str(), words.as_str());
            let mut notice = notices.later(&self.accounts, number, &route, said, at, now)?;
            // Afterwards it would look as if the event were still to come.
            if let Span::Time(from, _) = entry.span {
                notice.until = Some(from.max(then + LATE) - server + now.unix);
            }
            (at > now.unix).then_some((at, notice))
        });
        Some(Ahead::There(all.collect()))
    }
}

impl Alerts {
    /// Leaves the next ones of all accounts together, as many as an iPhone keeps. Those of an
    /// account that isn't known yet stay with the system, and take their part of the room.
    fn leave_the_next(&self, known: &mut [(String, Ahead)], now: i64) {
        let others = self.reminders.values().filter(|one| {
            let is_known = known.iter().any(|(owner, _)| *owner == one.owner);
            one.at > now && !is_known
        });
        let room = MOST.saturating_sub(others.count());
        let lists = known.iter().filter_map(|(_, ahead)| match ahead {
            Ahead::There(all) => Some(all),
            Ahead::Over => None,
        });
        let moments = lists.flatten().map(|(at, _)| *at).collect();
        let Some(limit) = limit(moments, room) else {
            return;
        };
        for (_, ahead) in known {
            if let Ahead::There(all) = ahead {
                all.retain(|(at, _)| *at < limit);
            }
        }
    }

    fn take_back(
        &mut self,
        is_here: impl Fn(&str) -> bool,
        known: &[(String, Ahead)],
        forgotten: &[String],
        now: i64,
    ) {
        self.reminders.retain(|_, one| one.at > now - KEPT);
        let is_gone = |id: &str, one: &Given| {
            if !is_here(&one.owner) || forgotten.iter().any(|mark| services::is_about(id, mark)) {
                return true;
            }
            let own = known.iter().find(|(owner, _)| *owner == one.owner);
            match own.map(|(_, ahead)| ahead) {
                None => false,
                Some(Ahead::Over) => true,
                // One that was shown stays until someone has seen it. The clocks aren't quite the
                // same each time, so one that is due in a moment may be gone from the list.
                Some(Ahead::There(all)) => {
                    one.at > now + SAME && !all.iter().any(|(_, notice)| notice.id == id)
                }
            }
        };
        let gone = self.reminders.iter().filter(|(id, one)| is_gone(id, one));
        let gone: Vec<String> = gone.map(|(id, _)| id.clone()).collect();
        for id in gone {
            self.reminders.remove(&id);
            self.given.remove(&id);
            self.out
                .retain(|own| !matches!(own, Alert::Later(_, notice) if notice.id == id));
            self.out.push(Alert::TakeBack(id));
        }
    }

    /// Whether these say the same. When one is over follows from its words.
    fn is_same(one: &Notice, other: &Notice) -> bool {
        let until = other.until;
        Notice {
            until,
            ..one.clone()
        } == *other
    }

    /// After a start the system gets all of them again. Android forgets them when the phone is
    /// turned off.
    fn hand_over(&mut self, known: Vec<(String, Ahead)>, now: i64) {
        for (owner, ahead) in known {
            let Ahead::There(all) = ahead else { continue };
            for (at, notice) in all {
                let id = notice.id.clone();
                let has_it = self.given.get(&id).is_some_and(|(then, own)| {
                    (at - then).abs() < SAME && Self::is_same(own, &notice)
                });
                if has_it {
                    continue;
                }
                // Another run gave it, and the person may have come by a touch on it.
                let kept = self.reminders.get(&id);
                let is_kept = kept.is_some_and(|one| (at - one.at).abs() < SAME);
                if is_kept && !self.given.contains_key(&id) && at - now < EARLY {
                    self.given.insert(id, (at, notice));
                    continue;
                }
                let owner = owner.clone();
                self.reminders.insert(id.clone(), Given { owner, at });
                self.given.insert(id, (at, notice.clone()));
                self.out.push(Alert::Later(at, Box::new(notice)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_ones_have_room_whoever_they_belong_to() {
        assert_eq!(limit(vec![30, 10, 20], 3), None);
        assert_eq!(limit(vec![30, 10, 20], 2), Some(30));
        assert_eq!(limit(vec![30, 10, 20], 0), Some(10));
        assert_eq!(limit(vec![], 0), None);
    }
}
