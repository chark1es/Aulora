//! What waits for someone beside the messages. The server has this list, so it and what was seen
//! are the same on every device. This keeps up with it, sends what someone has seen, and stores
//! the last list for when there is no connection.

use aulora_api::{
    Id,
    notifications::{
        Deed, FOR_YOU_MS, MAX_FOR_YOU, NoticeKind, Reason, SeeForYou, SeenForYou, Waits,
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    Entry, Kind, Known, Place,
    account::{Cx, One, lost, review},
    book::Work,
    list::{entry, is_beside_chat},
    short::object,
    table::sort,
    words,
};

/// So long after something was heard the list is stored, so that much at once is stored once.
const SOON: u64 = 5_000;
/// More rows than this aren't stored.
const ROWS: usize = 400;

/// The list as it was, in the account's store. It has content, and is never in a ledger.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Kept {
    /// When it was like this, by the server's clock.
    pub at: Option<i64>,
    pub rows: Vec<Entry>,
    /// Seen here, and the server hasn't said yet that it knows.
    pub seen: Vec<SeenForYou>,
}
object!(Kept default {
    at: "at",
    rows: "rows",
    seen: "seen",
});

/// What was seen, on its way to the server.
#[derive(Debug)]
pub(crate) struct Seeing {
    /// Nothing until it was sent in this run of the app.
    pub op: Option<Id>,
    pub seen: SeenForYou,
}

fn covers(seen: &SeenForYou, id: &Id, at: i64) -> bool {
    at <= seen.until && seen.entries.as_ref().is_none_or(|all| all.contains(id))
}

fn newest(entries: &mut Vec<Waits>) {
    sort(entries, |a, b| (a.at, &a.id) > (b.at, &b.id));
    entries.truncate(MAX_FOR_YOU);
}

impl One {
    pub(crate) fn list_stream(&self) -> String {
        format!("for_you:{}", self.me)
    }

    // What the server says.

    pub(crate) fn all_waits(&mut self, mut entries: Vec<Waits>, cx: &mut Cx<'_>) {
        newest(&mut entries);
        for one in &entries {
            if one.seen {
                self.unannounce(one, cx);
            }
            self.replace(one, cx);
        }
        self.waits = Some(entries);
        cx.step.changed = true;
    }

    pub(crate) fn one_waits(&mut self, id: &Id, new: Option<Waits>, cx: &mut Cx<'_>) {
        if let Some(new) = &new {
            self.replace(new, cx);
        }
        let Some(all) = &mut self.waits else { return };
        let old = all.iter().position(|one| one.id == *id);
        let old = old.map(|at| all.remove(at));
        if let Some(new) = new {
            all.push(new);
            newest(all);
            // It may be about what someone has in front of them.
            let front = cx.shared.front.iter();
            let front = front.filter(|view| view.account == self.number);
            let places: Vec<Place> = front.map(|view| view.place.clone()).collect();
            for place in places {
                self.saw(&place, cx);
            }
        } else if let Some(old) = old {
            self.unannounce(&old, cx);
        }
        cx.step.changed = true;
    }

    /// Seen on this device or on another one.
    pub(crate) fn were_seen(&mut self, seen: &SeenForYou, cx: &mut Cx<'_>) {
        let mut found = vec![];
        for one in self.waits.iter_mut().flatten() {
            if !one.seen && covers(seen, &one.id, one.at) {
                one.seen = true;
                found.push(one.clone());
            }
        }
        for one in &found {
            self.unannounce(one, cx);
        }
        cx.step.changed = true;
    }

    /// Another call of the same person takes the place of the one before it, also on screen.
    fn replace(&mut self, new: &Waits, cx: &mut Cx<'_>) {
        let mut all = self.waits.iter().flatten();
        let old = all.find(|own| own.id == new.id && own.subject != new.subject);
        if let Some(old) = old.cloned() {
            self.unannounce(&old, cx);
        }
    }

    /// Takes the notice about it away.
    fn unannounce(&mut self, one: &Waits, cx: &mut Cx<'_>) {
        let subject = &one.subject;
        let id = match one.kind {
            NoticeKind::Card => format!("card:{subject}"),
            NoticeKind::MissedCall => format!("missed:{subject}"),
            NoticeKind::Meeting => format!("meeting:{subject}"),
            NoticeKind::Review => {
                let mut queue = self.queue.iter().flatten();
                let found = queue.find(|own| own.entry.as_ref() == Some(subject));
                let Some(found) = found else { return };
                review(&found.item)
            }
            NoticeKind::Connection => {
                let mut all = self.connections.iter().flatten();
                let found = all.find(|own| own.id.as_ref() == Some(subject));
                let Some(id) = found.and_then(lost) else {
                    return;
                };
                id
            }
            // Nobody is told of files in another way.
            NoticeKind::File | NoticeKind::Message | NoticeKind::Ring => return,
        };
        self.take_away(&[id], cx);
    }

    /// The notices about these rows. A meeting has one for each time that it was told of.
    fn take_away(&mut self, rows: &[String], cx: &mut Cx<'_>) {
        self.hide(cx, |one| {
            rows.iter().any(|row| {
                let rest = one.id.strip_prefix(row.as_str());
                rest.is_some_and(|rest| {
                    rest.is_empty() || row.starts_with("meeting:") && rest.starts_with(':')
                })
            })
        });
    }

    /// The titles that the list still needs.
    pub(crate) fn untitled(&self) -> (Vec<Id>, Vec<Id>) {
        let mut cards = vec![];
        let mut meetings = vec![];
        for one in self.waits.iter().flatten() {
            let id = &one.subject;
            match one.kind {
                NoticeKind::Card if !self.cards.contains_key(id) => cards.push(id.clone()),
                NoticeKind::Meeting if self.meeting_of(id).is_none() => meetings.push(id.clone()),
                _ => {}
            }
        }
        (cards, meetings)
    }

    /// Nobody can say what this is about, so it can't be shown.
    pub(crate) fn forget_subject(&mut self, subject: &Id) {
        if let Some(all) = &mut self.waits {
            all.retain(|one| one.subject != *subject);
        }
    }

    // The rows.

    fn is_seen(&self, id: &Id, at: i64) -> bool {
        self.seeing.iter().any(|own| covers(&own.seen, id, at))
    }

    /// The entry of the server about something that has a list of its own.
    pub(crate) fn wait_for(&self, kind: NoticeKind, subject: Option<&Id>) -> Option<&Waits> {
        let mut all = self.waits.iter().flatten();
        all.find(|one| one.kind == kind && Some(&one.subject) == subject)
    }

    /// Fills in what the server says about a row: when, whether it is new, and what to mark.
    pub(crate) fn marked(&self, row: Entry, one: Option<&Waits>) -> Entry {
        let Some(one) = one else {
            // The server doesn't count it, so it is new on no device.
            return Entry { new: false, ..row };
        };
        Entry {
            at: Some(one.at),
            new: !one.seen && !self.is_seen(&one.id, one.at),
            can_be_seen: true,
            mark: Some((one.id.clone(), one.at)),
            ..row
        }
    }

    /// Cards, missed calls and meetings. The rest have lists of their own.
    pub(crate) fn waiting_rows(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let all = self.waits.iter().flatten();
        let all = all.filter(|one| one.at > now - FOR_YOU_MS);
        all.filter_map(|one| {
            let row = self.row_of(one, account)?;
            let reason = match one.deed {
                Deed::Commented => Reason::Follow,
                _ => Reason::Mention,
            };
            let effective = self.choices.effective(row.place.channel(), now);
            Some(Entry {
                quiet: !effective.wants(reason),
                ..self.marked(row, Some(one))
            })
        })
        .collect()
    }

    fn row_of(&self, one: &Waits, account: &dyn Known) -> Option<Entry> {
        let subject = &one.subject;
        let title = || {
            let who = one.by.as_ref();
            let who = who.map_or("Someone", |who| crate::account::name(account, who));
            match one.kind {
                NoticeKind::MissedCall => words::missed(who, one.count),
                _ => words::deed(who, one.deed),
            }
        };
        Some(match one.kind {
            NoticeKind::Card => {
                let card = self.cards.get(subject);
                let place = Place::Card {
                    board: card.map(|card| card.board.clone()),
                    card: subject.clone(),
                };
                Entry {
                    who: one.by.clone(),
                    text: card.map(|card| words::cut(&card.title)),
                    ..entry(format!("card:{subject}"), Kind::Card, place, title())
                }
            }
            NoticeKind::MissedCall => {
                let place = match &one.channel {
                    Some(channel) => Place::Channel {
                        channel: channel.clone(),
                        message: None,
                    },
                    None => Place::Call {
                        call: subject.clone(),
                        channel: None,
                    },
                };
                let id = format!("missed:{subject}");
                let channel = one.channel.as_ref();
                Entry {
                    who: one.by.clone(),
                    text: channel.and_then(|own| words::place(account, own, false)),
                    count: one.count,
                    ..entry(id, Kind::MissedCall, place, title())
                }
            }
            NoticeKind::Meeting => {
                let meeting = self.meeting_of(subject);
                let place = Place::Meeting {
                    meeting: subject.clone(),
                };
                let text = match one.deed {
                    Deed::Opened => "Open now",
                    Deed::Moved => "It has another time",
                    Deed::Cancelled => "Cancelled",
                    _ => "You are invited",
                };
                let title = meeting.map_or("A meeting".into(), |own| words::cut(&own.title));
                let starts = meeting.filter(|_| one.deed != Deed::Cancelled);
                Entry {
                    who: meeting.map(|own| own.created_by.clone()),
                    text: Some(text.into()),
                    when: starts.map(|own| own.starts_at),
                    ..entry(format!("meeting:{subject}"), Kind::Meeting, place, title)
                }
            }
            // These are rows of their own lists. The others are never on this one.
            NoticeKind::Review
            | NoticeKind::Connection
            | NoticeKind::File
            | NoticeKind::Message
            | NoticeKind::Ring => return None,
        })
    }

    /// The last list, for as long as this run of the app doesn't know enough for its own.
    pub(crate) fn kept_rows(&self) -> Option<Vec<Entry>> {
        self.kept.at.filter(|_| !self.settled)?;
        let rows = self.kept.rows.iter().cloned();
        let rows = rows.map(|row| {
            let seen = row
                .mark
                .as_ref()
                .is_some_and(|(id, at)| self.is_seen(id, *at));
            Entry {
                new: row.new && !seen,
                // The marks of a chat need the messages, which aren't here.
                can_be_seen: row.mark.is_some(),
                ..row
            }
        });
        Some(rows.collect())
    }

    // What someone has seen.

    /// Marks rows that aren't in the chat, by their own ID.
    pub fn see(&mut self, ids: &[String], cx: &mut Cx<'_>) {
        self.see_those(|row| ids.contains(&row.id), false, cx);
        self.take_away(ids, cx);
    }

    /// The same for all of them.
    pub fn see_rest(&mut self, cx: &mut Cx<'_>) {
        self.see_those(|_| true, true, cx);
    }

    pub(crate) fn see_those(
        &mut self,
        wanted: impl Fn(&Entry) -> bool,
        all: bool,
        cx: &mut Cx<'_>,
    ) {
        let server = cx.server(self.number);
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let rows = self.kept_rows();
        let rows = rows.unwrap_or_else(|| self.others(account, server));
        let rows = rows
            .into_iter()
            .filter(|row| row.new && is_beside_chat(row.kind) && wanted(row));
        let (mut marks, mut gone, mut until) = (vec![], vec![], 0);
        for row in rows {
            if let Some((id, at)) = row.mark {
                marks.push(id);
                until = until.max(at);
            }
            gone.push(row.id);
        }
        if gone.is_empty() {
            return;
        }
        if !marks.is_empty() {
            let entries = (!all).then_some(marks);
            let seen = SeenForYou { entries, until };
            self.seeing.push(Seeing { op: None, seen });
            // It may have to wait for a connection, also beyond the end of the app.
            self.keep_list(cx);
        }
        self.take_away(&gone, cx);
        cx.step.changed = true;
    }

    /// Sends what this run of the app hasn't sent yet.
    pub(crate) fn send_seen(&mut self, cx: &mut Cx<'_>) {
        if !self.begun {
            return;
        }
        for own in self.seeing.iter_mut().filter(|own| own.op.is_none()) {
            let command = SeeForYou {
                entries: own.seen.entries.clone(),
                until: own.seen.until,
            };
            if let Some((op, dos)) = cx.accounts.change(self.number, &command, cx.now) {
                cx.step.dos.extend(dos);
                own.op = Some(op);
            }
        }
    }

    /// The server has an answer to one of them. False if it is for something else.
    pub(crate) fn sent_seen(&mut self, op: &Id, taken: bool, cx: &mut Cx<'_>) -> bool {
        let mut all = self.seeing.iter();
        let Some(at) = all.position(|own| own.op.as_ref() == Some(op)) else {
            return false;
        };
        let own = self.seeing.remove(at);
        if taken {
            self.were_seen(&own.seen, cx);
        }
        self.keep_list(cx);
        cx.step.changed = true;
        true
    }

    // The store.

    pub(crate) fn touch(&mut self, cx: &Cx<'_>) {
        self.keep_due.get_or_insert(cx.now.ticks + SOON);
    }

    /// Stores the list if it is another one, once it is whole.
    pub(crate) fn look_at_kept(&mut self, cx: &mut Cx<'_>) {
        let server = cx.server(self.number);
        let Some(account) = cx.accounts.account(self.number) else {
            return;
        };
        let whole = account.is_online()
            && self.choices.is_known()
            && !self.is_loading()
            && !self.looks_at_threads();
        if !whole {
            return;
        }
        self.settled = true;
        if self.keep_due.is_none_or(|at| at > cx.now.ticks) {
            return;
        }
        self.keep_due = None;
        let mut rows = self.live_rows(account, server);
        rows.truncate(ROWS);
        if rows != self.kept.rows || self.kept.at.is_none() {
            self.kept.rows = rows;
            self.kept.at = Some(server);
            self.keep_list(cx);
        }
    }

    pub(crate) fn keep_list(&mut self, cx: &mut Cx<'_>) {
        // What an earlier run left there isn't known yet.
        if !self.is_read {
            return;
        }
        self.kept.seen = self.seeing.iter().map(|own| own.seen.clone()).collect();
        let work = Work::KeepList(Box::new(self.kept.clone()));
        cx.step.jobs.push(self.job(work));
    }

    /// From an earlier run of the app.
    pub(crate) fn kept_before(&mut self, mut kept: Kept) {
        let seen = std::mem::take(&mut kept.seen).into_iter();
        let mut all: Vec<Seeing> = seen.map(|seen| Seeing { op: None, seen }).collect();
        all.append(&mut self.seeing);
        self.seeing = all;
        self.kept = kept;
    }

    /// Nobody may see any of it any more.
    pub(crate) fn lose_list(&mut self, cx: &mut Cx<'_>) {
        self.waits = None;
        self.seeing.clear();
        self.settled = false;
        self.keep_due = None;
        if self.kept != Kept::default() {
            self.kept = Kept::default();
            self.keep_list(cx);
        }
    }
}
