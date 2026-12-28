//! Planned meetings, from their stream.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Failure, Id,
    meetings::{AskToJoin, Asked, GetMeeting, Meeting, MeetingChange, StopAsking},
};
use aulora_api_client::{News, Reader};
use aulora_client_connections::{
    meeting::{Door, Past, Planned, STREAM, is_over},
    words::ahead,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Ctx, Part, Say,
    cabinet::{Came, Job},
    loaded::Loaded,
};

const CACHE: &str = "connections.meetings";

#[derive(Serialize, Deserialize)]
struct Kept {
    at: i64,
    planned: Planned,
}

#[derive(Default)]
pub struct Meetings {
    planned: Planned,
    /// When the server said so last. Nothing before it did.
    at: Option<i64>,
    /// Whether the connection keeps it up to date.
    live: bool,
    reader: Option<Reader>,
    /// The person may not see any, or they are turned off here.
    closed: Option<Failure>,
    past: Past,
    page: Loaded<Vec<Meeting>>,
    /// Those that a link leads to and no list has.
    ones: BTreeMap<Id, Loaded<Meeting>>,
    /// The doors at which someone waits, in this run of the app and on this device. Only
    /// here the app may join for them.
    waits: BTreeSet<Id>,
    asks: Vec<(Id, Id)>,
}

impl Meetings {
    pub fn planned(&self) -> &Planned {
        &self.planned
    }

    /// When the server said so last. Up to date while [`Meetings::is_live`].
    pub fn at(&self) -> Option<i64> {
        self.at
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Why there are none to see.
    pub fn closed(&self) -> Option<&Failure> {
        self.closed.as_ref()
    }

    /// Those that are over or cancelled, the last ones first, after
    /// [`Services::open_past`](crate::Services::open_past).
    pub fn past(&self) -> &[Meeting] {
        self.past.all()
    }

    pub fn has_older(&self) -> bool {
        self.past.has_more()
    }

    pub fn is_loading_past(&self) -> bool {
        self.page.is_loading()
    }

    pub fn past_problem(&self) -> Option<&Failure> {
        self.page.problem()
    }

    /// Any meeting that is known here, also a past one.
    pub fn get(&self, meeting: &Id) -> Option<&Meeting> {
        let one = || self.ones.get(meeting)?.get();
        let past = || self.past.get(meeting).or_else(one);
        self.planned.get(meeting).or_else(past)
    }

    /// How the search for a meeting stands that isn't in any list, after
    /// [`Services::open_meeting`](crate::Services::open_meeting).
    pub fn search(&self, meeting: &Id) -> Option<&Loaded<Meeting>> {
        self.ones.get(meeting)
    }

    /// Asks for one by itself, unless it is known. `again` is for another try.
    pub(crate) fn open_one(&mut self, ctx: &mut Ctx<'_>, meeting: &Id, again: bool) {
        if self.get(meeting).is_some() {
            return;
        }
        let known = self.ones.get(meeting);
        if known.is_some_and(|one| one.is_loading() || !again) {
            return;
        }
        let ticket = ctx.ask(&GetMeeting {
            meeting: meeting.clone(),
        });
        // Without a connection nobody has asked, and the next one tries again.
        if ticket.is_none() {
            return;
        }
        self.ones.entry(meeting.clone()).or_default().asks(ticket);
        ctx.changed(Part::Meetings);
    }

    /// The calls of meetings that this person hosts, while they go on.
    pub(crate) fn hosted_calls(&self) -> Vec<Id> {
        let hosted = self.planned.all().iter().filter(|one| one.hosts);
        hosted.filter_map(|one| one.call.clone()).collect()
    }

    /// Whether someone waits at this door on this device.
    pub fn waits(&self, meeting: &Id) -> bool {
        self.waits.contains(meeting)
    }

    pub(crate) fn begin(&self, ctx: &mut Ctx<'_>) {
        ctx.step.jobs.push(Job::read(CACHE));
    }

    /// Follows the stream, unless it does already.
    pub(crate) fn follow(&mut self, ctx: &mut Ctx<'_>) {
        if self.reader.is_none() {
            let followed = ctx.accounts.follow(ctx.number, STREAM, None, ctx.now);
            self.reader = ctx.sent(followed);
        }
    }

    pub(crate) fn offline(&mut self, ctx: &mut Ctx<'_>) {
        if std::mem::take(&mut self.live) {
            self.at = Some(ctx.server);
            ctx.changed(Part::Meetings);
        }
    }

    pub(crate) fn hear(&mut self, ctx: &mut Ctx<'_>, news: &News) {
        match news {
            News::Snapshot { stream, data, .. } if stream == STREAM => {
                self.closed = None;
                self.live = self.planned.begin(data);
                self.news(ctx);
            }
            News::Event {
                stream, kind, data, ..
            } if stream == STREAM => {
                let data = data.as_ref().unwrap_or(&Value::Null);
                if kind == "meeting" && data["meeting"].is_null() {
                    // It is gone, or no longer theirs to see. Whoever looks at it asks anew.
                    let gone = data["id"].as_str().unwrap_or_default();
                    self.past.retain(|one| one.id.as_str() != gone);
                    self.ones.retain(|id, _| id.as_str() != gone);
                }
                // One that is over stays with the past ones, for example when it gets a note.
                let change = serde_json::from_value::<MeetingChange>(data.clone());
                let changed = change.ok().and_then(|change| change.meeting);
                let past = changed.filter(|one| kind == "meeting" && is_over(one, ctx.server));
                if past.is_some_and(|one| self.past.replace(&one)) {
                    ctx.changed(Part::Meetings);
                    return;
                }
                if self.planned.hear(kind, data) {
                    self.news(ctx);
                }
            }
            News::Ready { stream } if stream == STREAM => {
                self.live = true;
                ctx.changed(Part::Meetings);
            }
            News::Delayed { stream, .. } if stream == STREAM => self.offline(ctx),
            News::Closed { stream, error } if stream == STREAM => {
                self.close(ctx);
                self.closed = Some(error.clone());
            }
            _ => {}
        }
    }

    /// Nothing may stay, here or on the device.
    pub(crate) fn close(&mut self, ctx: &mut Ctx<'_>) {
        if let Some(reader) = self.reader.take() {
            ctx.unfollow(reader);
        }
        *self = Self::default();
        ctx.step.jobs.push(Job::write(CACHE, String::new()));
        ctx.changed(Part::Meetings);
    }

    fn news(&mut self, ctx: &mut Ctx<'_>) {
        self.at = Some(ctx.server);
        // One that is over goes to the others.
        self.past.retain(|one| self.planned.get(&one.id).is_none());
        let kept = Kept {
            at: ctx.server,
            planned: self.planned.clone(),
        };
        let text = serde_json::to_string(&kept).unwrap_or_default();
        ctx.step.jobs.push(Job::write(CACHE, text));
        ctx.changed(Part::Meetings);
        self.look(ctx);
    }

    /// Whether a door has opened to someone who waits, or never will.
    fn look(&mut self, ctx: &mut Ctx<'_>) {
        for id in std::mem::take(&mut self.waits) {
            let title = self.planned.get(&id).map(|one| one.title.clone());
            let title = title.unwrap_or_default();
            match self.planned.door(&id, ctx.server) {
                Some(Door::Join) => ctx.step.says.push(Say::Enter(id)),
                Some(Door::Waits { .. } | Door::Asked) => {
                    self.waits.insert(id);
                }
                Some(Door::Declined { .. }) => {
                    ctx.tell(format!("A host didn’t let you in to “{title}”."));
                }
                Some(Door::Ask | Door::Early { .. }) => {
                    // The stream may not have said yet that they wait.
                    if self.asks.iter().any(|(_, meeting)| *meeting == id) {
                        self.waits.insert(id);
                    } else {
                        ctx.tell(format!("Nobody answered at “{title}”. You can ask again."));
                    }
                }
                Some(Door::Over | Door::Cancelled) | None => {
                    ctx.tell("The meeting that you waited for won’t take place any more.");
                }
            }
        }
    }

    pub(crate) fn wait(&mut self, ctx: &mut Ctx<'_>, meeting: &Id) {
        let command = AskToJoin {
            meeting: meeting.clone(),
        };
        if self.waits.contains(meeting) {
            return;
        }
        if let Some(op) = ctx.change(&command) {
            self.asks.push((op, meeting.clone()));
            self.waits.insert(meeting.clone());
            ctx.changed(Part::Meetings);
        }
    }

    pub(crate) fn stop(&mut self, ctx: &mut Ctx<'_>, meeting: &Id) {
        self.waits.remove(meeting);
        self.asks.retain(|(_, own)| own != meeting);
        // Even if it fails, the server forgets them after a while.
        let _ = ctx.change(&StopAsking {
            meeting: meeting.clone(),
        });
        ctx.changed(Part::Meetings);
    }

    /// Whether an operation asks at a door.
    pub(crate) fn knows(&self, op: &Id) -> bool {
        self.asks.iter().any(|(own, _)| own == op)
    }

    /// Whether it was an answer from a door.
    pub(crate) fn done(
        &mut self,
        ctx: &mut Ctx<'_>,
        op: &Id,
        result: Result<&Value, &Failure>,
    ) -> bool {
        let Some(at) = self.asks.iter().position(|(own, _)| own == op) else {
            return false;
        };
        let (_, meeting) = self.asks.remove(at);
        match result {
            Ok(output) => match serde_json::from_value::<Asked>(output.clone()) {
                Ok(Asked::Join) => {
                    let waited = self.waits.take(&meeting);
                    ctx.step.says.extend(waited.map(Say::Enter));
                }
                // The stream says it too, and it can come before or after this.
                Ok(Asked::Waiting { waiting }) if self.planned.own(&meeting).is_none() => {
                    let change = serde_json::json!({
                        "meeting": meeting,
                        "own": waiting,
                        "waiting": [],
                    });
                    self.planned.hear("waiting", &change);
                }
                Ok(Asked::Waiting { .. }) => {}
                Ok(Asked::Declined { retry_at }) => {
                    self.waits.remove(&meeting);
                    let left = ahead(retry_at, ctx.server);
                    ctx.tell(format!("A host turned you away. You can ask again {left}."));
                }
                Err(_) => {
                    self.waits.remove(&meeting);
                }
            },
            Err(failure) => {
                self.waits.remove(&meeting);
                ctx.tell(failure.message.clone());
            }
        }
        ctx.changed(Part::Meetings);
        true
    }

    /// Reads the past ones, or those before the last one that is here.
    pub(crate) fn open_past(&mut self, ctx: &mut Ctx<'_>, more: bool) {
        if self.page.is_loading() || (more && !self.past.has_more()) {
            return;
        }
        if !more {
            self.past = Past::default();
        }
        self.next_page(ctx);
    }

    fn next_page(&mut self, ctx: &mut Ctx<'_>) {
        let ticket = ctx.ask(&self.past.question(ctx.server));
        self.page.asks(ticket);
        ctx.changed(Part::Meetings);
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        let mut ones = self.ones.values_mut();
        if ones.any(|one| one.answered(ticket, answer, ctx.server)) {
            ctx.changed(Part::Meetings);
            return true;
        }
        if !self.page.answered(ticket, answer, ctx.server) {
            return false;
        }
        if self.page.problem().is_none() {
            let page = self.page.get().cloned().unwrap_or_default();
            if self.past.take(page, ctx.server) {
                self.next_page(ctx);
            }
        }
        ctx.changed(Part::Meetings);
        true
    }

    pub(crate) fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: &Came) {
        if let Came::Found(text) = came
            && slot == CACHE
            && self.at.is_none()
            && self.closed.is_none()
            && let Ok(kept) = serde_json::from_str::<Kept>(text)
        {
            (self.planned, self.at) = (kept.planned, Some(kept.at));
            ctx.changed(Part::Meetings);
        }
    }

    pub(crate) fn tick(&mut self, ctx: &mut Ctx<'_>) {
        self.look(ctx);
        ctx.changed(Part::Meetings);
    }

    pub(crate) fn wake(&self, server: i64) -> Option<i64> {
        self.planned.wake(server)
    }
}
