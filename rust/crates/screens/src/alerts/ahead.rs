//! Reminders of the events in someone's own calendar. The server tells people about meetings, and
//! nobody tells them about these. The phone's system shows them by itself, also while the app is
//! stopped, so it gets them beforehand, and others whenever something about them changes.

use std::collections::BTreeSet;

use aulora_account::{Do, Now, Standing};
use aulora_api::connections::Service;
use aulora_client_connections::{
    calendar::Span,
    day::{DAY, MINUTE, local},
};
use aulora_client_notices::{Content, Notice};

use super::{
    Alert, Alerts, Allowed, WRITE_AGAIN,
    listed::{Given, Reminders, State, Version, mark},
};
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

/// The first moment that has no room any more, if only so many can be given. Nothing if all can.
fn limit(mut moments: Vec<i64>, room: usize) -> Option<i64> {
    moments.sort_unstable();
    moments.get(room).copied()
}

/// What becomes of a reminder that there is.
enum Fate {
    Stays,
    /// It may not come any more, but may lie there if it has.
    Quiet,
    Goes,
}

/// What is known about the reminders of one account.
enum Ahead {
    /// Nobody may see any of them now, also none that was shown already.
    Over,
    /// The device knows them.
    There {
        /// All that are to come.
        all: Vec<(i64, Notice)>,
        /// The events that are still there, and since when that is all of them. See
        /// [`Agenda::remindable`](aulora_connections::Agenda::remindable).
        events: Option<(i64, BTreeSet<String>)>,
        /// The person wants to hear nothing now.
        is_quiet: bool,
    },
}

impl Client {
    /// Gives the system the reminders that it doesn't have, and takes back what isn't true now.
    pub(super) fn remind_ahead(&mut self, now: Now) {
        let (is_other, forgotten) = self.sections.services.reminds();
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        let looks = std::mem::take(&mut alerts.looks);
        if !looks && !is_other && !self.reminds_who_leaves() {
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

    /// Whether the system may still show something of an account that somebody has just signed out of.
    /// That can't wait until the phone has forgotten the sign-in: the app can end before that.
    fn reminds_who_leaves(&self) -> bool {
        let given = self.alerts.iter().flat_map(|own| own.reminders.0.values());
        let mut given = given.filter(|one| one.state != State::Gone);
        let all = self.accounts.all().iter();
        let leaving: Vec<String> = all.filter(|own| own.is_leaving()).map(lasting).collect();
        !leaving.is_empty() && given.any(|one| leaving.contains(&one.owner))
    }

    /// The app has written [`Alert::List`], or it couldn't. The reminders that waited for it follow in
    /// [`Client::alerts`].
    pub fn listed(&mut self, is_written: bool, now: Now) {
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        alerts.listed = alerts.listing.take().filter(|_| is_written);
        alerts.unlisted = (!is_written).then_some(now.ticks + WRITE_AGAIN);
        // It can be another one again by now.
        alerts.list(now);
    }

    /// The system has taken what [`Alert::Later`] had, or it has refused it. Ask for
    /// [`Client::alerts`] afterwards.
    pub fn reminded(&mut self, one: &Version, is_there: bool, now: Now) {
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        alerts.flying.remove(&one.id);
        let own = alerts.reminders.0.get_mut(&one.id);
        let own = own.filter(|own| (own.at, own.mark) == (one.at, one.mark));
        // One that was refused stays wanted, for the next time that somebody comes to the app.
        if let Some(own) = own.filter(|own| is_there && own.state == State::Wanted) {
            own.state = State::Given;
        }
        alerts.list(now);
    }

    /// The system has lost what [`Alert::TakeBack`] had. Ask for [`Client::alerts`] afterwards.
    pub fn taken_back(&mut self, id: &str, now: Now) {
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        let all = &mut alerts.reminders.0;
        if all.get(id).is_some_and(|one| one.state == State::Gone) {
            all.remove(id);
        }
        alerts.list(now);
    }

    /// The answer to [`Alert::Look`]: the reminders that the system still has to show, and those that
    /// lie on the screen. Whatever isn't in the list like this goes, and whatever is missing comes
    /// again.
    pub fn system_has(&mut self, waits: &[Version], shown: &[Version], now: Now) -> Vec<Do> {
        if let Some(alerts) = &mut self.alerts {
            alerts.compare(waits, shown, now.unix);
            alerts.list(now);
        }
        self.after(vec![], now)
    }

    /// Nothing while something is missing that they depend on. Then the system keeps what it has,
    /// but for what somebody chose on this phone: see [`Alerts::take_back`].
    fn ahead(&self, number: u64, now: Now) -> Option<Ahead> {
        let account = self.accounts.account(number)?;
        // Whoever signs in again gets them back.
        if account.is_leaving()
            || account.lapse().is_some()
            || account.lists.standing() == Standing::Outside
        {
            return Some(Ahead::Over);
        }
        let services = &self.sections.services.of(number)?.services;
        let calendar = services.calendar();
        if calendar.reminder().is_none() {
            // They have chosen "Never" on this phone. That needs nothing of the server.
            return Some(Ahead::Over);
        }
        let links = services.links();
        links.all().get()?;
        if links.active(Service::GoogleCalendar).is_none() {
            return Some(Ahead::Over);
        }
        let notices = &self.alerts.as_ref()?.notices;
        match self.notices_allowed() {
            Allowed::Unknown => return None,
            Allowed::Yes => {}
            Allowed::NotAsked | Allowed::No => {
                return Some(Ahead::There {
                    all: vec![],
                    events: None,
                    is_quiet: false,
                });
            }
        }
        let server = time(account, now);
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
        let events = calendar.remindable();
        let nothing = ("", "");
        let heard = notices.later(&self.accounts, number, "", nothing, now.unix, now);
        Some(Ahead::There {
            all: all.collect(),
            events: events.map(|(since, marks)| (since - server + now.unix, marks)),
            is_quiet: heard.is_none(),
        })
    }
}

impl Alerts {
    /// Leaves the next ones of all accounts together, as many as an iPhone keeps. Those of an
    /// account that isn't known yet stay with the system, and take their part of the room.
    fn leave_the_next(&self, known: &mut [(String, Ahead)], now: i64) {
        let others = self.reminders.0.values().filter(|one| {
            let is_known = known.iter().any(|(owner, _)| *owner == one.owner);
            one.at > now && one.state != State::Gone && !is_known
        });
        let room = MOST.saturating_sub(others.count());
        let lists = known.iter().filter_map(|(_, ahead)| match ahead {
            Ahead::There { all, .. } => Some(all),
            Ahead::Over => None,
        });
        let moments = lists.flatten().map(|(at, _)| *at).collect();
        let Some(limit) = limit(moments, room) else {
            return;
        };
        for (_, ahead) in known {
            if let Ahead::There { all, .. } = ahead {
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
        let is_kept = |one: &Given| one.state == State::Gone || one.at > now - KEPT;
        self.reminders.0.retain(|_, one| is_kept(one));
        let fate = |id: &str, one: &Given| {
            if one.state == State::Gone {
                return Fate::Stays;
            }
            // Whatever the clocks say, and also if its moment has come: a system can be late.
            if !is_here(&one.owner)
                || forgotten.iter().any(|mark| services::is_about(id, mark))
                || self.says_too_much(one)
            {
                return Fate::Goes;
            }
            let own = known.iter().find(|(owner, _)| *owner == one.owner);
            let mut is_unwelcome = self.is_unwelcome(one);
            match own.map(|(_, ahead)| ahead) {
                Some(Ahead::Over) => return Fate::Goes,
                Some(Ahead::There {
                    all,
                    events,
                    is_quiet,
                }) => {
                    if all.iter().any(|(_, notice)| notice.id == id) {
                        return Fate::Stays;
                    }
                    // One that was shown stays until someone has seen it. The clocks aren't quite
                    // the same each time, so one that is due in a moment may be gone from the list.
                    if one.at > now + SAME {
                        return Fate::Goes;
                    }
                    // Its event can be gone since then, also while the app was closed.
                    let is_there = |marks: &BTreeSet<String>| {
                        marks.iter().any(|mark| services::is_about(id, mark))
                    };
                    let events = events.as_ref().filter(|(since, _)| one.at >= *since);
                    if events.is_some_and(|(_, marks)| !is_there(marks)) {
                        return Fate::Goes;
                    }
                    is_unwelcome |= *is_quiet;
                }
                None => {}
            }
            if !is_unwelcome || one.state == State::Quiet {
                Fate::Stays
            } else if one.at > now {
                Fate::Goes
            } else {
                // Nobody knows whether it was shown. If it was, it does no harm there.
                Fate::Quiet
            }
        };
        let all = self.reminders.0.iter();
        let all = all.map(|(id, one)| (id.clone(), fate(id, one)));
        for (id, fate) in all.collect::<Vec<_>>() {
            match fate {
                Fate::Stays => {}
                Fate::Quiet => self.turn(&id, State::Quiet),
                Fate::Goes => {
                    self.turn(&id, State::Gone);
                    self.given.remove(&id);
                    self.forget(&id);
                    self.withdraw(id);
                }
            }
        }
    }

    fn turn(&mut self, id: &str, state: State) {
        if let Some(one) = self.reminders.0.get_mut(id) {
            one.state = state;
        }
    }

    /// Whether the system has more of it than somebody wants to be seen now. What they choose on this
    /// phone needs nothing of the server, so it counts without a connection too.
    fn says_too_much(&self, one: &Given) -> bool {
        let settings = self.notices.settings();
        !settings.on
            || matches!(
                (one.shows, settings.content),
                (Content::Full, Content::Who | Content::Nothing) | (Content::Who, Content::Nothing)
            )
    }

    /// The same for what they don't want to hear now, or not at its moment.
    fn is_unwelcome(&self, one: &Given) -> bool {
        let settings = self.notices.settings();
        let is_heard = one.cue.is_some_and(|cue| !settings.sounds.has(cue));
        is_heard || self.notices.is_quiet_at(one.at)
    }

    /// Has the system forget one. An iPhone shows a reminder without asking anybody, so it loses it
    /// at once. If the app ends before the list is written, [`Alert::Look`] finds what is missing.
    /// Android asks the list, and could bring back what is still in there.
    fn withdraw(&mut self, id: String) {
        let to = if self.is_iphone {
            &mut self.out
        } else {
            &mut self.held
        };
        to.push(Alert::TakeBack(id));
    }

    /// An earlier run may have ended before it was done.
    pub(super) fn take_up(&mut self, kept: Reminders) {
        let gone = kept.0.iter().filter(|(_, one)| one.state == State::Gone);
        // The file says so already.
        let gone = gone.map(|(id, _)| Alert::TakeBack(id.clone()));
        self.out.extend(gone);
        if self.is_iphone {
            self.out.push(Alert::Look);
        }
        self.listed = Some(kept.clone());
        self.reminders = kept;
    }

    /// Somebody comes to the app: what the system has refused is worth another try.
    pub(super) fn try_again(&mut self) {
        let Self {
            reminders,
            given,
            flying,
            looks,
            ..
        } = self;
        for (id, one) in &reminders.0 {
            if one.state == State::Wanted && !flying.contains(id) && given.remove(id).is_some() {
                *looks = true;
            }
        }
    }

    fn compare(&mut self, waits: &[Version], shown: &[Version], now: i64) {
        fn is_right(one: &Version, own: &Given) -> bool {
            own.state != State::Gone && (own.at, own.mark) == (one.at, one.mark)
        }
        let all = || waits.iter().chain(shown);
        let wrong = all().filter(|one| {
            let own = self.reminders.0.get(&one.id);
            !own.is_some_and(|own| is_right(one, own))
        });
        let wrong: BTreeSet<String> = wrong.map(|one| one.id.clone()).collect();
        for (id, own) in &mut self.reminders.0 {
            if !own.state.may_come() {
                continue;
            }
            let has_it = !wrong.contains(id) && all().any(|one| one.id == *id);
            if has_it {
                own.state = State::Given;
            } else if own.at > now && (wrong.contains(id) || !self.flying.contains(id)) {
                // It comes again as soon as its words are known.
                own.state = State::Wanted;
                self.given.remove(id);
                self.looks = true;
            }
        }
        // First of all, so that whatever comes in its place stays.
        self.out.extend(wrong.into_iter().map(Alert::TakeBack));
    }

    /// The system hasn't got it yet, and doesn't need it as it was.
    fn forget(&mut self, id: &str) {
        let is_it = |own: &Alert| matches!(own, Alert::Later(_, notice) if notice.id == id);
        self.held.retain(|own| !is_it(own));
        self.out.retain(|own| !is_it(own));
        self.flying.remove(id);
    }

    /// Has the list written if it is another one than in the file. Whatever the system is to get or to
    /// lose waits for that.
    pub(super) fn list(&mut self, now: Now) {
        if self.unlisted.is_some_and(|at| at > now.ticks) {
            return self.let_go();
        }
        let is_list = |own: &Alert| matches!(own, Alert::List(_));
        if self.listing.is_some() && !self.out.iter().any(is_list) {
            // The app is writing one now, and says when it is done.
            return;
        }
        if self.listed.as_ref() == Some(&self.reminders) {
            self.listing = None;
            self.out.retain(|own| !is_list(own));
            return self.hand_out(now.unix);
        }
        // What the system has said can wait until it has said all of it. If the app ends before
        // that, the next run does a bit too much.
        let allows_same = |listed: &Reminders| listed.allows_as(&self.reminders);
        let is_urgent = !self.held.is_empty() || !self.listed.as_ref().is_some_and(allows_same);
        let mut all = self.reminders.0.values();
        if !is_urgent && (!self.flying.is_empty() || all.any(|one| one.state == State::Gone)) {
            return;
        }
        if let Ok(text) = serde_json::to_string(&self.reminders) {
            self.out.retain(|own| !is_list(own));
            self.out.push(Alert::List(text));
            self.listing = Some(self.reminders.clone());
            self.unlisted = None;
        }
    }

    /// The file has them now. Those whose event has begun meanwhile say nothing new.
    fn hand_out(&mut self, now: i64) {
        let Self { held, flying, .. } = self;
        held.retain(|own| match own {
            Alert::Later(at, notice) if notice.until.unwrap_or(*at) <= now => {
                flying.remove(&notice.id);
                false
            }
            _ => true,
        });
        self.out.append(&mut self.held);
    }

    /// There is no file, and so nothing in it that may still be shown. What is to go can go.
    fn let_go(&mut self) {
        let is_gone = |own: &Alert| matches!(own, Alert::TakeBack(_));
        let held = std::mem::take(&mut self.held);
        let (gone, waits): (Vec<Alert>, Vec<Alert>) = held.into_iter().partition(is_gone);
        self.out.extend(gone);
        self.held = waits;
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
            let Ahead::There { all, .. } = ahead else {
                continue;
            };
            for (at, notice) in all {
                let id = notice.id.clone();
                let has_it = self.given.get(&id).is_some_and(|(then, own)| {
                    (at - then).abs() < SAME && Self::is_same(own, &notice)
                });
                if has_it {
                    continue;
                }
                let mark = mark(&notice);
                let kept = self.reminders.0.get(&id);
                let kept = kept.filter(|one| one.state != State::Gone);
                let same = kept.filter(|one| (at - one.at).abs() < SAME && one.mark == mark);
                // The same one keeps its moment, so that the list still allows what the system has.
                let same = same.map(|one| (one.at, one.state));
                let is_other = kept.is_some() && same.is_none();
                let (at, state) = same.unwrap_or((at, State::Wanted));
                // Another run gave it, and the person may have come by a touch on it. Only what the
                // system has confirmed counts, and one that says something else takes its place.
                let is_new = !self.given.contains_key(&id);
                let is_done = state == State::Given && is_new && at - now < EARLY;
                if is_done || state == State::Quiet {
                    self.given.insert(id, (at, notice));
                    continue;
                }
                let one = Given {
                    owner: owner.clone(),
                    at,
                    shows: self.notices.settings().content,
                    cue: notice.cue,
                    mark,
                    state,
                };
                self.forget(&id);
                if is_other && self.is_iphone {
                    self.withdraw(id.clone());
                }
                self.reminders.0.insert(id.clone(), one);
                self.flying.insert(id.clone());
                self.given.insert(id, (at, notice.clone()));
                self.held.push(Alert::Later(at, Box::new(notice)));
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
