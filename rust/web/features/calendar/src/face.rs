//! What one view of the calendar knows, and what it asks for. It belongs to its view, so
//! nothing of one account is left for the next.
use crate::has;
use aulora_api::{
    Id,
    access::Addon,
    calendar::{Calendar, Calendars, EventList, Events},
    connections::{Access, Service},
    meetings::{ListMeetings, Meeting},
};
use aulora_client_connections::{
    calendar::{Entry, Key, Plan, View, entries, plan, writable},
    day::{DAY, Date, local, moment},
    meeting::{Planned, STREAM},
};
use aulora_web_client::StreamUpdate;
use aulora_web_connections::{hides, links, offset, page_owner};
use aulora_web_shell::{Draft, Place, Route, Shell, follow_stream};
use aulora_web_workspace::{MISSED, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::Cell, collections::BTreeMap, time::Duration};

/// Weeks begin on Monday.
pub const FIRST: u8 = 1;
/// How many ranges stay, so that going back shows something at once.
const KEPT: usize = 8;
/// The most that the server gives at once.
const PAST: i64 = 100;
const TICK: Duration = Duration::from_secs(20);

/// Two moments, and the second isn't part of it.
type Range = (i64, i64);

/// What the account's stream said. It goes on without a view, because nobody can stop
/// listening there.
#[derive(Clone, Copy)]
struct News {
    /// Counts the changes at Google.
    events: RwSignal<u32>,
    /// Counts the answers of Google to what somebody here changed.
    writes: RwSignal<u32>,
}

thread_local! {
    static NEWS: Cell<Option<News>> = const { Cell::new(None) };
}

fn news() -> News {
    if let Some(news) = NEWS.get() {
        return news;
    }
    let (_, owner) = page_owner();
    let news = owner.with(|| News {
        events: RwSignal::new(0),
        writes: RwSignal::new(0),
    });
    workspace().hear(move |kind, _| match kind {
        "calendar" => news.events.update(|count| *count += 1),
        "calendar.write" => news.writes.update(|count| *count += 1),
        MISSED => {
            news.events.update(|count| *count += 1);
            news.writes.update(|count| *count += 1);
        }
        _ => {}
    });
    NEWS.set(Some(news));
    news
}

#[derive(Clone)]
struct Known {
    /// Of the question that brought it. A later one knows better.
    number: u32,
    at: i64,
    list: EventList,
}

/// What somebody wants from the dialogs. They are in a part of their own, which is loaded with
/// the first of these.
#[derive(Clone)]
pub enum Wish {
    Entry(Key),
    /// A new event, at this time or at the next good one.
    New(Option<(Date, u16)>),
    Calendars,
}

#[derive(Clone, Copy)]
pub struct Face {
    pub shell: Shell,
    /// The chosen day.
    pub on: RwSignal<Date>,
    pub view: RwSignal<View>,
    pub now: RwSignal<i64>,
    pub today: Memo<Date>,
    pub range: Memo<Range>,
    pub calendars: RwSignal<Option<Vec<Calendar>>>,
    lists: RwSignal<BTreeMap<Range, Known>>,
    planned: RwSignal<Planned>,
    past: RwSignal<BTreeMap<Range, Vec<Meeting>>>,
    /// The question whose answer isn't here yet.
    asking: RwSignal<Option<u32>>,
    /// Why the events that are shown couldn't be read, and why the names of the calendars couldn't.
    problem: RwSignal<Option<String>>,
    unnamed: RwSignal<Option<String>>,
    asked: StoredValue<u32>,
    grant: Memo<Option<Id>>,
    pub entries: Memo<Vec<Entry>>,
    pub plans: Memo<Vec<Plan>>,
    pub wish: RwSignal<Option<Wish>>,
    /// The event that someone writes. Empty without one.
    pub draft: Draft,
    /// Notes of answers that aren't sent, by the marks of their events, as JSON.
    pub notes: Draft,
}

impl Face {
    pub fn new(shell: Shell, place: Place) -> Self {
        let now = RwSignal::new(shell.live().server_time());
        let today = Memo::new(move |_| local(now.get(), &offset).0);
        let (on, view) = (
            RwSignal::new(today.get_untracked()),
            RwSignal::new(View::default()),
        );
        let range = Memo::new(move |_| view.get().range(on.get(), FIRST, &offset));
        let calendars = RwSignal::new(None::<Vec<Calendar>>);
        let lists = RwSignal::new(BTreeMap::<Range, Known>::new());
        let planned = RwSignal::new(Planned::default());
        let past = RwSignal::new(BTreeMap::<Range, Vec<Meeting>>::new());
        let shown = Memo::new(move |_| {
            let range = range.get();
            let mut meetings = planned.with(|planned| planned.all().to_vec());
            past.with(|past| {
                let past = past.get(&range).into_iter().flatten();
                let new = past.filter(|one| planned.with(|planned| planned.get(&one.id).is_none()));
                meetings.extend(new.cloned());
            });
            let calendars = calendars.get().unwrap_or_default();
            lists.with(|lists| {
                let known = lists.get(&range);
                let events = known.map_or(&[][..], |known| known.list.events.as_slice());
                entries(events, &meetings, &calendars, range, &offset)
            })
        });
        let plans = Memo::new(move |_| {
            let days = view.get().days(on.get(), FIRST);
            shown.with(|entries| plan(entries, days, &offset))
        });
        let user = shell.user().get_untracked();
        let stream = format!("user:{}", user.as_ref().map(Id::as_str).unwrap_or_default());
        let face = Self {
            shell,
            on,
            view,
            now,
            today,
            range,
            calendars,
            lists,
            planned,
            past,
            asking: RwSignal::new(None),
            problem: RwSignal::new(None),
            unnamed: RwSignal::new(None),
            asked: StoredValue::new(0),
            grant: Memo::new(move |_| links().grant(Service::GoogleCalendar)),
            entries: shown,
            plans,
            wish: RwSignal::new(None),
            draft: Draft::new(shell, stream.clone(), "calendar.event".into()),
            notes: Draft::new(shell, stream, "calendar.notes".into()),
        };
        face.follow(place);
        face
    }

    fn follow(self, place: Place) {
        let shell = self.shell;
        // A link to a day.
        Effect::new(move |_| {
            if let Route::CalendarDay(day) = place.route.get()
                && let Some(day) = Date::parse(day.as_str())
            {
                self.on.set(day);
                self.view.set(View::Day);
            }
        });
        let ticking = set_interval_with_handle(
            move || {
                self.now.try_set(shell.live().server_time());
            },
            TICK,
        )
        .ok();
        let may = || {
            workspace().me().with(|_| ());
            has(Addon::ScheduledCalls)
        };
        follow_stream(shell, STREAM, may, move |update| {
            if self.planned.is_disposed() {
                return;
            }
            self.planned.update(|planned| match update {
                StreamUpdate::Snapshot { data, .. } => {
                    planned.begin(data);
                }
                StreamUpdate::Event {
                    kind,
                    data: Some(data),
                    ..
                } => {
                    planned.hear(kind, data);
                }
                StreamUpdate::Closed(_) => *planned = Planned::default(),
                _ => {}
            });
        });
        on_cleanup(move || {
            if let Some(ticking) = ticking {
                ticking.clear();
            }
        });
        // With another account at Google everything there is somebody else's.
        Effect::new(move |before: Option<Option<Id>>| {
            let grant = self.grant.get();
            if before.is_some_and(|before| before != grant) {
                self.calendars.set(None);
                self.lists.set(BTreeMap::new());
                self.problem.set(None);
                self.unnamed.set(None);
                self.asking.set(None);
            }
            grant
        });
        let news = news();
        Effect::new(move |_| {
            news.events.track();
            if place.visible.get() && self.grant.with(Option::is_some) {
                self.read_calendars();
            }
        });
        Effect::new(move |_| {
            news.events.track();
            let range = self.range.get();
            if place.visible.get() && self.grant.with(Option::is_some) {
                self.read(range);
            }
        });
        // The stream has only those that aren't over.
        let count = Memo::new(move |_| self.planned.with(|planned| planned.all().len()));
        Effect::new(move |_| {
            count.with(|_| ());
            let range = self.range.get();
            let now = self.now.get_untracked();
            if place.visible.get() && range.0 < now && has(Addon::ScheduledCalls) {
                self.read_past(range, now);
            }
        });
    }

    /// Counts what Google answered to changes. Tracks it.
    pub fn answers(self) -> u32 {
        news().writes.get()
    }

    /// What couldn't be read. Tracks it.
    pub fn problem(self) -> Option<String> {
        self.problem.get().or_else(|| self.unnamed.get())
    }

    /// Reads again what is shown.
    pub fn refresh(self) {
        news().events.update(|count| *count += 1);
    }

    fn read_calendars(self) {
        let grant = self.grant.get_untracked();
        spawn_local(async move {
            let found = self.shell.http().ask(&Calendars {}).await;
            if self.grant.try_get_untracked() != Some(grant) {
                return;
            }
            match found {
                Ok(found) => {
                    self.unnamed.set(None);
                    self.calendars.set(Some(found));
                }
                Err(failure) => {
                    if hides(&failure) {
                        self.calendars.set(None);
                    }
                    self.unnamed.set(Some(failure.message));
                }
            }
        });
    }

    fn read(self, range: Range) {
        let grant = self.grant.get_untracked();
        let number = self.asked.get_value() + 1;
        self.asked.set_value(number);
        self.asking.set(Some(number));
        spawn_local(async move {
            let (from, to) = range;
            let found = self.shell.http().ask(&Events { from, to }).await;
            if self.grant.try_get_untracked() != Some(grant) {
                return;
            }
            let last = self.asking.get_untracked() == Some(number);
            if last {
                self.asking.set(None);
            }
            match found {
                Ok(list) => {
                    if last {
                        self.problem.set(None);
                    }
                    let at = self.shell.live().server_time();
                    self.lists.update(|lists| {
                        if lists.get(&range).is_none_or(|one| one.number < number) {
                            lists.insert(range, Known { number, at, list });
                        }
                        while lists.len() > KEPT {
                            let oldest = lists.iter().min_by_key(|(_, one)| one.number);
                            let Some(oldest) = oldest.map(|(range, _)| *range) else {
                                break;
                            };
                            lists.remove(&oldest);
                        }
                    });
                }
                Err(failure) => {
                    if hides(&failure) {
                        self.lists.set(BTreeMap::new());
                    }
                    if last {
                        self.problem.set(Some(failure.message));
                    }
                }
            }
        });
    }

    fn read_past(self, range: Range, now: i64) {
        spawn_local(async move {
            let question = ListMeetings {
                // One of the evening before can go on into this range.
                from: Some(range.0 - DAY),
                until: Some(range.1.min(now)),
                after: None,
                limit: Some(PAST),
            };
            // Without them the calendar still shows the rest.
            let Ok(found) = self.shell.http().ask(&question).await else {
                return;
            };
            self.past.try_update(|past| {
                if past.len() >= KEPT {
                    past.clear();
                }
                past.insert(range, found);
            });
        });
    }

    /// What was read of the days that are shown. Tracks it.
    pub fn list<T>(self, read: impl FnOnce(&EventList) -> T) -> Option<T> {
        let range = self.range.get();
        self.lists
            .with(|lists| lists.get(&range).map(|known| read(&known.list)))
    }

    /// When that was. Tracks it.
    pub fn read_at(self) -> Option<i64> {
        let range = self.range.get();
        self.lists.with(|lists| Some(lists.get(&range)?.at))
    }

    pub fn is_asking(self) -> bool {
        self.asking.with(Option::is_some)
    }

    /// How a meeting stands. Tracks it.
    pub fn door(self, meeting: &Meeting) -> Option<String> {
        let now = self.now.get();
        self.planned
            .with(|planned| Some(planned.door(&meeting.id, now)?.words(meeting, now)))
    }

    /// Whether someone has connected Google Calendar. Tracks it.
    pub fn is_connected(self) -> bool {
        self.grant.with(Option::is_some)
    }

    /// What Aulora may do there. Tracks it.
    pub fn access(self) -> Option<Access> {
        links().active(Service::GoogleCalendar)?.access
    }

    /// Whether someone can add an event. Tracks it.
    pub fn can_write(self) -> bool {
        let some = self.calendars.with(|all| {
            let all = all.as_deref().unwrap_or_default();
            !writable(all).is_empty()
        });
        some && self.access() == Some(Access::Write)
    }

    /// Nine o'clock on the chosen day. Nothing if that is today, when the next half hour is a
    /// better start.
    pub fn morning(self) -> Option<i64> {
        let on = self.on.get_untracked();
        (on != self.today.get_untracked()).then(|| moment(on, 9 * 60, &offset).first())
    }

    pub fn can_write_untracked(self) -> bool {
        untrack(|| self.can_write())
    }

    pub fn wants(self, wish: Wish) {
        self.wish.set(Some(wish));
    }
}
