//! The meetings that this person may see, and the guests that they answer for. Both
//! come on one stream. It outlives every view, because whoever waits at a door is let
//! in wherever they are in the client.
use crate::{Known, Running, has, plan::NewMeeting, root};
use aulora_api::{
    Code, Command, Id,
    access::Addon,
    guests::{GetLobby, LobbyChange},
    meetings::{AskToJoin, Asked, Meeting, StopAsking},
    read,
};
use aulora_client_calls::{asked, invite::Lobbies};
use aulora_client_connections::{
    day::MINUTE,
    meeting::{Door, Planned, STREAM},
    words::ahead,
};
use aulora_web_calls::join_meeting;
use aulora_web_client::{StreamUpdate, Subscription};
use aulora_web_identity::act;
use aulora_web_shell::{Shell, pause};
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::Cell, collections::BTreeMap, time::Duration};

const TICK: Duration = Duration::from_secs(1);
/// How long a question rests that a busy server left open.
const AGAIN: Duration = Duration::from_secs(5);

/// What the form begins with. The form itself is loaded when it is opened.
#[derive(Clone, PartialEq)]
pub enum Draft {
    /// The start and the length, if somebody chose them already.
    New(Option<i64>, Option<i64>),
    Change(Box<Meeting>),
}

/// A command whose answer is read by `aulora-client-calls`.
#[derive(Serialize, Deserialize)]
struct Plain<C>(C);

impl<C: Command> Command for Plain<C> {
    const NAME: &'static str = C::NAME;
    type Output = Value;
}

#[derive(Clone, Copy)]
pub struct Book {
    pub shell: Shell,
    pub known: Known,
    /// `None` until the server has said what there is.
    planned: RwSignal<Option<Planned>>,
    /// Why there are no meetings here.
    pub closed: RwSignal<Option<String>>,
    pub lobbies: RwSignal<Lobbies>,
    /// The server's time, whenever something here looks different with it.
    pub now: RwSignal<i64>,
    /// What is being planned or changed.
    pub draft: RwSignal<Option<Draft>>,
    /// The new meeting that is on its way. Nothing without an account, or while the workspace has
    /// no meetings.
    pub new: RwSignal<Option<NewMeeting>>,
    /// The doors at which this page waits. `None` until the stream has said so too.
    doors: StoredValue<BTreeMap<Id, Option<Door>>>,
    stream: StoredValue<Option<Subscription>, LocalStorage>,
    /// Changes with the account, so that a late answer isn't used for another.
    round: StoredValue<u32>,
    /// Counts the events about guests.
    news: StoredValue<u32>,
}

thread_local! {
    static BOOK: Cell<Option<Book>> = const { Cell::new(None) };
}

pub fn book() -> Book {
    if let Some(book) = BOOK.get() {
        return book;
    }
    let (shell, owner, known) = root();
    // The page owns it, and not the view that happens to be the first.
    let book = owner.with(|| Book::new(shell, known));
    BOOK.set(Some(book));
    book
}

/// Runs whenever something that it reads changes. An effect for each use would have
/// its own code.
pub fn on_change(run: impl Fn() + 'static) {
    fn start(run: Box<dyn Fn()>) {
        Effect::new(move |_| run());
    }
    start(Box::new(run));
}

impl Book {
    fn new(shell: Shell, known: Known) -> Self {
        let book = Self {
            shell,
            known,
            planned: RwSignal::new(None),
            closed: RwSignal::new(None),
            lobbies: RwSignal::new(Lobbies::default()),
            now: RwSignal::new(shell.live().server_time()),
            draft: RwSignal::new(None),
            new: RwSignal::new(None),
            doors: StoredValue::new(BTreeMap::new()),
            stream: StoredValue::new_local(None),
            round: StoredValue::new(0),
            news: StoredValue::new(0),
        };
        let user = shell.account();
        // Someone who isn't a member yet has neither.
        let offered = Memo::new(move |_| {
            let on = has(Addon::ScheduledCalls) || has(Addon::GuestCalls);
            user.get().filter(|_| on)
        });
        on_change(move || {
            book.clear();
            if offered.with(Option::is_some) {
                let live = shell.live();
                let stream = live.subscribe(STREAM, move |update| book.hear(update));
                book.stream.set_value(Some(stream));
            }
        });
        let plans = Memo::new(move |_| user.get().filter(|_| has(Addon::ScheduledCalls)));
        on_change(move || {
            // It belongs to this effect, so it ends when somebody else is here.
            let new = plans.with(Option::is_some);
            let new = new.then(|| untrack(|| NewMeeting::new(shell, known, book.draft)));
            book.new.set(new);
        });
        let call = Memo::new(move |_| {
            let guests = has(Addon::GuestCalls);
            aulora_web_calls::present().filter(|_| guests)
        });
        on_change(move || {
            if let Some(call) = call.get() {
                book.ask_for_guests(call);
            }
        });
        on_change(move || {
            if let Some((starts_at, minutes)) = known.plan.get() {
                known.plan.set(None);
                book.draft.set(Some(Draft::New(starts_at, minutes)));
            }
        });
        set_interval(move || book.tick(), TICK);
        book
    }

    fn clear(self) {
        self.round.update_value(|round| *round += 1);
        self.stream.set_value(None);
        self.doors.set_value(BTreeMap::new());
        self.planned.set(None);
        self.closed.set(None);
        self.lobbies.set(Lobbies::default());
        self.known.knocks.set(0);
        self.known.running.set(vec![]);
        // The first round only begins, and somebody can have pressed a button before this part
        // was here. In every other one somebody else may be here.
        if self.round.get_value() > 1 {
            self.draft.set(None);
            self.known.guests.set(None);
            self.known.plan.set(None);
        }
    }

    /// Returns the calls that had one. An answer that is on its way counts for nothing.
    fn forget_lobbies(self) -> Vec<Id> {
        self.news.update_value(|news| *news += 1);
        let calls = self.lobbies.with_untracked(Lobbies::calls);
        self.lobbies.set(Lobbies::default());
        calls
    }

    fn hear(self, update: &StreamUpdate) {
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                let mut planned = Planned::default();
                if planned.begin(data) {
                    self.closed.set(None);
                    self.planned.set(Some(planned));
                    // The event that took a lobby away can be among those that are missing.
                    for call in self.forget_lobbies() {
                        self.ask_for_guests(call);
                    }
                } else {
                    let old = "This page is too old to show meetings. Reload it.";
                    self.closed.set(Some(old.to_owned()));
                }
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => {
                if kind == "lobby" {
                    if let Some(LobbyChange { call, lobby }) = read::<LobbyChange>(data) {
                        self.news.update_value(|news| *news += 1);
                        self.lobbies.update(|all| all.set(call, lobby));
                    }
                } else {
                    self.planned.update(|planned| {
                        planned.get_or_insert_default().hear(kind, data);
                    });
                }
            }
            StreamUpdate::Closed(failure) => {
                self.planned.set(None);
                self.forget_lobbies();
                self.closed.set(Some(failure.message.clone()));
            }
            _ => return,
        }
        self.settle();
    }

    fn tick(self) {
        let before = self.now.get_untracked();
        let now = self.shell.live().server_time();
        let wakes = [
            self.planned
                .with_untracked(|planned| planned.as_ref()?.wake(before)),
            self.lobbies.with_untracked(|lobbies| lobbies.wake(before)),
        ];
        let due = wakes.into_iter().flatten().any(|at| at <= now);
        if due || now.div_euclid(MINUTE) != before.div_euclid(MINUTE) {
            self.settle();
        }
    }

    /// Tells the rest of the page how things stand now, and goes in where a door that
    /// this page waits at has opened.
    fn settle(self) {
        let now = self.shell.live().server_time();
        self.now.set(now);
        let (knocks, running) = self.planned.with_untracked(|planned| {
            let Some(planned) = planned else {
                return (0, vec![]);
            };
            let running = planned.all().iter().filter_map(|meeting| {
                Some(Running {
                    call: meeting.call.clone()?,
                    meeting: meeting.id.clone(),
                    title: meeting.title.clone(),
                    hosts: meeting.hosts,
                })
            });
            let knocks = u32::try_from(planned.knocks(now)).unwrap_or(u32::MAX);
            (knocks, running.collect())
        });
        if self.known.knocks.get_untracked() != knocks {
            self.known.knocks.set(knocks);
        }
        if self.known.running.with_untracked(|was| *was != running) {
            self.known.running.set(running);
        }
        for meeting in self.opened(now) {
            self.shell.say("The door is open. You're going in.");
            self.join(meeting);
        }
    }

    /// The doors that have opened. They aren't waited at any more.
    fn opened(self, now: i64) -> Vec<Id> {
        let mut opened = vec![];
        self.planned.with_untracked(|planned| {
            let Some(planned) = planned else { return };
            self.doors.update_value(|doors| {
                doors.retain(|meeting, was| {
                    let is = planned.door(meeting, now);
                    match (*was, is) {
                        (_, Some(Door::Waits { .. } | Door::Asked)) => {
                            *was = is;
                            true
                        }
                        // The stream is a moment behind the answer.
                        (None, Some(Door::Early { .. } | Door::Ask)) => true,
                        (was, Some(Door::Join)) => {
                            if was.is_none_or(|was| was.opened(Door::Join)) {
                                opened.push(meeting.clone());
                            }
                            false
                        }
                        _ => false,
                    }
                });
            });
        });
        opened
    }

    // What views read. All of these track.

    /// Reads the meetings, once they are here.
    pub fn read<T>(self, read: impl FnOnce(&Planned) -> T) -> Option<T> {
        self.planned.with(|planned| planned.as_ref().map(read))
    }

    pub fn meeting(self, id: &Id) -> Option<Meeting> {
        self.read(|planned| planned.get(id).cloned()).flatten()
    }

    pub fn door(self, id: &Id) -> Option<Door> {
        let now = self.now.get();
        self.read(|planned| planned.door(id, now)).flatten()
    }

    // What a reader does.

    pub fn join(self, meeting: Id) {
        let call = self.planned.with_untracked(|planned| {
            let found = planned.as_ref()?.get(&meeting)?;
            found.call.clone()
        });
        join_meeting(meeting, call);
    }

    /// The one button at a door.
    pub fn press(self, meeting: Id) {
        let now = self.now.get_untracked();
        let door = self
            .planned
            .with_untracked(|planned| planned.as_ref()?.door(&meeting, now));
        match door {
            Some(Door::Join) => self.join(meeting),
            Some(Door::Early { .. } | Door::Ask) => spawn_local(self.ask(meeting)),
            Some(Door::Waits { .. } | Door::Asked) => {
                self.doors.update_value(|doors| {
                    doors.remove(&meeting);
                });
                aulora_web_identity::run(self.shell, StopAsking { meeting }, |()| {});
            }
            _ => {}
        }
    }

    async fn ask(self, meeting: Id) {
        let command = AskToJoin {
            meeting: meeting.clone(),
        };
        let round = self.round.get_value();
        let answer = act(self.shell, &Plain(command)).await;
        if self.round.get_value() != round {
            return;
        }
        match answer.as_ref().and_then(asked) {
            Some(Asked::Join) => self.join(meeting),
            Some(Asked::Waiting { .. }) => self.wait_here(meeting),
            Some(Asked::Declined { retry_at }) => {
                let left = ahead(retry_at, self.shell.live().server_time());
                self.shell
                    .tell(format!("A host turned you away. You can ask again {left}."));
            }
            None => {}
        }
    }

    /// This page goes in by itself once the door opens. Only the page where someone
    /// asked does so, or the one that shows the meeting. Otherwise each of their tabs
    /// would take the seat from the one before.
    pub fn wait_here(self, meeting: Id) {
        let new = self.doors.try_update_value(|doors| {
            let new = !doors.contains_key(&meeting);
            doors.entry(meeting).or_insert(None);
            new
        });
        // Whoever shows the door calls this again with each change.
        if new == Some(true) {
            self.settle();
        }
    }

    /// Asks who the guests of a call are. For someone who doesn't answer for them,
    /// there is no answer. The stream says only what changes, so a busy server is asked until
    /// it says who waits already.
    pub fn ask_for_guests(self, call: Id) {
        let round = self.round.get_value();
        spawn_local(async move {
            loop {
                let news = self.news.get_value();
                let question = GetLobby { call: call.clone() };
                let answer = self.shell.http().ask(&question).await;
                if self.round.get_value() != round {
                    return;
                }
                let lobby = match answer {
                    Ok(lobby) => lobby,
                    Err(failure)
                        if matches!(failure.code, Code::Unavailable | Code::RateLimited) =>
                    {
                        pause(AGAIN).await;
                        continue;
                    }
                    Err(_) => return,
                };
                // An event that came meanwhile can be newer than this answer.
                if self.news.get_value() == news {
                    self.lobbies.update(|all| all.set(call, lobby));
                    return;
                }
            }
        });
    }
}
