//! The one place that knows about calls on this page. It outlives every view,
//! because a call belongs to the page and not to what is on screen.
mod devices;
mod network;
mod pictures;
mod powers;
mod views;
mod writer;
pub(crate) use devices::{own_picture, plain as constraints};
pub(crate) use pictures::behind;
pub use {
    pictures::can_share,
    views::{Picture, Pictures, Size},
};

use crate::{
    line::{Covers, Engine, Kit, Line, MakeWriter, Voices},
    rooms,
    seats::{self, Seat},
};
use aulora_api::{
    Code, Command, Failure, Id, Query,
    calls::{
        CallChange, CallKind, Calls, DeclineCall, GetCall, GetGrant, GetRelay, Granted, JoinCall,
        LeaveCall, Media, ReportConnected, SetMedia, ShareScreen, ShareState, StartCall,
        StayInCall, VideoCodec,
    },
    meetings::JoinMeeting,
    read,
};
use aulora_client_calls::{
    Effect as Step, Line as Number, Off, Service, Session, Target,
    devices::{Devices, Uncovered},
    entry, granted, meeting_entry,
    moderate::Powers,
    network::{Network, Step as Saving},
    newest::Newest,
    scribe::Scribing,
};
use aulora_web_call::{
    MakeCover, Mine, Over, Page, Sound, Source, State, Status, Track as Heard, Trouble, Writer,
    decodes,
};
use aulora_web_client::{Link, Order, StreamUpdate, Subscription, new_id};
use aulora_web_shell::{Shell, pause};
use aulora_web_storage::Turn;
use js_sys::Array;
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::Duration,
};
use web_sys::MediaStream;

const STREAM: &str = "calls";
const TICK: Duration = Duration::from_secs(1);
/// Where this tab keeps its name. A reload keeps the seat with it.
const TAB: &str = "aulora.tab";
/// A question for a grant is repeated after these pauses. The engine asks again
/// by itself after them.
const AGAIN: [u64; 3] = [1, 2, 4];

/// A channel or conversation, as far as calls need it.
#[derive(Clone, PartialEq)]
pub struct Place {
    pub title: String,
    pub voice: bool,
    pub direct: bool,
}

/// What calls need to know of the workspace. All of these track.
#[derive(Clone, Copy)]
pub struct Facts {
    pub person: fn(&Id) -> String,
    pub channel: fn(&Id) -> Option<Place>,
    /// Whether the workspace wants calls. `None` for whoever isn't a member, and
    /// until it is known.
    pub switched_on: fn() -> Option<bool>,
    /// Whether this person owns the workspace.
    pub owner: fn() -> bool,
    /// The title of the planned meeting that has this call.
    pub meeting: fn(&Id) -> Option<String>,
    /// Whether this person may invite guests to a call, by its ID and channel.
    pub invites: fn(&Id, Option<&Id>) -> bool,
    /// Shows the guest links of the same call.
    pub invite: fn(Id, Option<Id>),
    /// What this person may do about the others in a call, by its ID and channel.
    pub powers: fn(&Id, Option<&Id>) -> Powers,
    /// Whether this person may start and stop transcripts.
    pub transcribes: fn() -> bool,
    /// Whether this person may read them.
    pub reads: fn() -> bool,
    /// This person answers the call, so nothing rings for it any more, in any tab.
    pub silence: fn(&Id),
    /// The same for one that they don't want, and that they didn't miss either.
    pub declined: fn(&Id),
    /// Whether the workspace allows a small window, and whether it allows a camera to be made
    /// smaller or turned off for somebody with a poor connection. Both are for emergencies,
    /// and hold during a call too.
    pub floats: fn() -> bool,
    pub lowers: fn() -> bool,
    /// Draws what is being said, by the ID of the transcript.
    pub text: fn(Id) -> AnyView,
}

struct Connection {
    number: Number,
    call: Id,
    generation: i64,
    line: Rc<dyn Line>,
    /// What it was told that everyone can show.
    codecs: RefCell<Vec<VideoCodec>>,
}

#[derive(Clone, Copy)]
pub struct Desk {
    pub shell: Shell,
    pub facts: Facts,
    engine: Engine,
    kit: StoredValue<Option<Kit>>,
    voice: Voices,
    maker: StoredValue<Option<MakeWriter>>,
    /// It was asked for. After a failure somebody has to ask again.
    fetched: StoredValue<bool>,
    /// They kept their voice out before it was here.
    kept_out: StoredValue<bool>,
    covers: Covers,
    coverer: StoredValue<Option<MakeCover>>,
    /// Counts each time that the camera goes on or off, to know a late answer.
    filming: StoredValue<u32>,
    /// The camera was asked for and isn't here yet. Whatever changes now holds for it too.
    pub opening: RwSignal<bool>,
    /// This person wants to be seen, whatever has become of the camera.
    seen_wanted: StoredValue<bool>,
    /// The same as `filming` for a shared screen, and for the microphone.
    showing: StoredValue<u32>,
    hearing: StoredValue<u32>,
    session: StoredValue<Option<Session>, LocalStorage>,
    connections: StoredValue<Vec<Connection>, LocalStorage>,
    /// Which line the microphone was opened for.
    microphone: StoredValue<Option<Number>>,
    /// What this person has chosen.
    pub devices: RwSignal<Devices>,
    /// The dialog for it.
    pub arranging: RwSignal<bool>,
    /// The camera is off because the room behind this person isn't covered. It is asked
    /// now what to do.
    pub unveiling: RwSignal<bool>,
    pub uncovered: RwSignal<Uncovered>,
    /// The microphone is sent as it is, although something was to be done to it.
    pub unshaped: RwSignal<bool>,
    /// What is held to talk.
    pub held: RwSignal<bool>,
    /// This one call was answered without the camera, whatever is chosen for all.
    unseen: StoredValue<bool>,
    /// What is done about a poor connection in this call, and what this person hasn't
    /// answered yet.
    network: StoredValue<Network>,
    pub saving: RwSignal<Option<Saving>>,
    /// The call that this person came into. A new line in it is no new arrival.
    arrived: StoredValue<Option<Id>>,
    /// This person's voice on its way into a transcript.
    writer: StoredValue<Option<Rc<dyn Writer>>, LocalStorage>,
    pub scribing: RwSignal<Scribing>,
    /// The last transcript of the present call, or of the one before, with that call.
    /// People read it afterwards.
    pub written: RwSignal<Option<(Id, Id)>>,
    /// The text stands beside the stage.
    pub along: RwSignal<bool>,
    /// The microphone as the call sends it.
    own_voice: StoredValue<Option<MediaStream>, LocalStorage>,
    /// What the stage shows, and how large.
    shown: StoredValue<BTreeMap<Picture, Size>>,
    /// The same for the small window, which has one.
    floating: StoredValue<Option<(Picture, Size)>>,
    /// What the engine was asked for after both.
    asked: StoredValue<BTreeMap<Picture, Size>>,
    /// What the server hears about the microphone and the camera, for each seat.
    reports: StoredValue<Newest<(Id, i64), Media>>,
    /// Whether a voice stays out of a transcript.
    choices: StoredValue<Newest<Id, bool>>,
    /// The identity of whoever shares, or nothing.
    sharer: StoredValue<String>,
    stream: StoredValue<Option<Subscription>, LocalStorage>,
    tab: StoredValue<Option<Turn>, LocalStorage>,
    /// Changes with the account, so that a late answer isn't used for another.
    round: StoredValue<u32>,
    /// Grows with every change of the session.
    seen: RwSignal<u32>,
    pub clock: RwSignal<u64>,
    /// How loud each identity is. Whoever is silent isn't in it.
    pub voices: RwSignal<BTreeMap<String, f32>>,
    /// Whose connection is poor, in the same way.
    pub weak: RwSignal<BTreeMap<String, f32>>,
    pub pictures: RwSignal<Pictures, LocalStorage>,
    /// Why nobody hears this person.
    pub trouble: RwSignal<Option<Trouble>>,
    /// Why this person hears nobody. Both can be so at once.
    pub silence: RwSignal<Option<Trouble>>,
    /// The same for the camera and the shared screen.
    pub picture: RwSignal<Option<Trouble>>,
    /// Whom this person has put out of calls.
    removed: RwSignal<Vec<powers::Removed>>,
    /// The engine is being loaded for a click that waits.
    pub loading: RwSignal<bool>,
    /// It couldn't be loaded.
    pub missing: RwSignal<bool>,
}

type Root = (Shell, Owner, Engine, Voices, Covers);

thread_local! {
    static ROOT: RefCell<Option<Root>> = const { RefCell::new(None) };
    static FACTS: Cell<Option<Facts>> = const { Cell::new(None) };
    static DESK: Cell<Option<Desk>> = const { Cell::new(None) };
}

/// What only somebody in a call needs. It comes with the engine, which is there before anybody
/// gets a seat. So whoever never joins one doesn't load it.
#[derive(Clone, Copy)]
pub struct Inside {
    connect: fn(Desk, Number),
    microphone: fn(Desk),
    camera: fn(Desk),
    share: fn(Desk),
    writer: fn(Desk),
    notice: fn(Desk),
    network: fn(Desk, u64),
    undo_saving: fn(Desk),
}

/// Reach it only from the part of the engine.
pub const INSIDE: Inside = Inside {
    connect: Desk::connect_now,
    microphone: Desk::fit_microphone_now,
    camera: Desk::open_camera_now,
    share: Desk::share_now,
    writer: Desk::fit_writer_now,
    notice: Desk::watch_notice_now,
    network: Desk::watch_network_now,
    undo_saving: Desk::undo_saving_now,
};

/// Once, before anything is drawn. The rest begins when it is needed.
pub fn begin(shell: Shell, engine: Engine, voice: Voices, covers: Covers) {
    let owner = Owner::current().expect("a page that is being built");
    rooms::begin();
    ROOT.set(Some((shell, owner, engine, voice, covers)));
}

/// Before anything of the part for calls is drawn, by whatever draws it. Whoever gave these
/// facts to [`begin`] would bring all that they ask into the first screen.
pub fn know(facts: Facts) {
    FACTS.set(Some(facts));
}

/// For what is only drawn beside the bar or on the page of a call, which have begun it. What
/// begins it would otherwise be in every part.
pub(crate) fn begun() -> Option<Desk> {
    DESK.get()
}

pub(crate) fn desk() -> Desk {
    if let Some(desk) = DESK.get() {
        return desk;
    }
    let root = ROOT.with_borrow(Clone::clone);
    let (shell, owner, engine, voice, covers) = root.expect("begin ran first");
    let facts = FACTS.get().expect("know ran first");
    // The page owns it, and not the view that happens to be the first.
    let desk = owner.with(|| {
        seats::begin(facts);
        Desk::new(shell, facts, engine, voice, covers)
    });
    DESK.set(Some(desk));
    rooms::own().begun.set(true);
    desk
}

/// Runs whenever something that it reads changes. An effect for each use would have
/// its own code.
pub(crate) fn on_change(run: impl Fn() + 'static) {
    fn start(run: Box<dyn Fn()>) {
        Effect::new(move |_| run());
    }
    start(Box::new(run));
}

/// A question whose answer is read by `aulora-client-calls`.
#[derive(Serialize, Deserialize)]
struct Plain<Q>(Q);

impl<Q: Query> Query for Plain<Q> {
    const NAME: &'static str = Q::NAME;
    type Output = Value;
}

/// The name of this tab for the server. A duplicated tab starts with the same
/// one, so whoever comes second takes another.
async fn tab() -> (Id, Option<Turn>) {
    let store = window().session_storage().ok().flatten();
    let kept = store
        .as_ref()
        .and_then(|store| store.get_item(TAB).ok().flatten())
        .and_then(Id::new);
    for id in kept.into_iter().chain([new_id()]) {
        let turn = Turn::take(&format!("{TAB}:{id}")).await;
        if matches!(turn, Ok(None)) {
            continue;
        }
        if let Some(store) = &store {
            let _ = store.set_item(TAB, id.as_str());
        }
        // Without locks, two copies of a tab share the seat. That is all.
        return (id, turn.ok().flatten());
    }
    (new_id(), None)
}

/// The relays that the server names, if it has any.
fn relays(relay: Option<&aulora_api::calls::Relay>) -> Array {
    relay.map_or_else(Array::new, |relay| {
        aulora_web_call::relays(&relay.urls, &relay.username, &relay.credential)
    })
}

impl Desk {
    fn new(shell: Shell, facts: Facts, engine: Engine, voice: Voices, covers: Covers) -> Self {
        let desk = Self {
            shell,
            facts,
            engine,
            kit: StoredValue::new(None),
            voice,
            maker: StoredValue::new(None),
            fetched: StoredValue::new(false),
            kept_out: StoredValue::new(false),
            covers,
            coverer: StoredValue::new(None),
            filming: StoredValue::new(0),
            opening: RwSignal::new(false),
            seen_wanted: StoredValue::new(false),
            showing: StoredValue::new(0),
            hearing: StoredValue::new(0),
            session: StoredValue::new_local(None),
            connections: StoredValue::new_local(vec![]),
            microphone: StoredValue::new(None),
            devices: RwSignal::new(devices::kept()),
            arranging: RwSignal::new(false),
            unveiling: RwSignal::new(false),
            uncovered: RwSignal::new(Uncovered::Failed),
            unshaped: RwSignal::new(false),
            held: RwSignal::new(false),
            unseen: StoredValue::new(false),
            network: StoredValue::new(Network::default()),
            saving: RwSignal::new(None),
            arrived: StoredValue::new(None),
            writer: StoredValue::new_local(None),
            scribing: RwSignal::new(Scribing::Off),
            written: RwSignal::new(None),
            along: RwSignal::new(false),
            own_voice: StoredValue::new_local(None),
            shown: StoredValue::new(BTreeMap::new()),
            floating: StoredValue::new(None),
            asked: StoredValue::new(BTreeMap::new()),
            reports: StoredValue::new(Newest::default()),
            choices: StoredValue::new(Newest::default()),
            sharer: StoredValue::new(String::new()),
            stream: StoredValue::new_local(None),
            tab: StoredValue::new_local(None),
            round: StoredValue::new(0),
            seen: RwSignal::new(0),
            clock: RwSignal::new(shell.live().clock()),
            voices: RwSignal::new(BTreeMap::new()),
            weak: RwSignal::new(BTreeMap::new()),
            pictures: RwSignal::new_local(BTreeMap::new()),
            trouble: RwSignal::new(None),
            silence: RwSignal::new(None),
            picture: RwSignal::new(None),
            removed: RwSignal::new(vec![]),
            loading: RwSignal::new(false),
            missing: RwSignal::new(false),
        };
        let user = shell.account();
        let user = Memo::new(move |_| user.get());
        on_change(move || {
            desk.clear();
            // Whoever is here now has their own.
            desk.devices.set(devices::kept());
            if let Some(user) = user.get() {
                spawn_local(desk.start(user));
            }
        });
        let link = shell.link();
        // Another round is another account, also if nothing else changes.
        let follows = Memo::new(move |_| {
            let ready = desk.read(|_| ()).is_some() && link.get() == Link::Online;
            (ready && (facts.switched_on)().is_some()).then(|| desk.round.get_value())
        });
        on_change(move || {
            if follows.get().is_some() {
                desk.follow();
            }
        });
        on_change(move || {
            let seats = desk.read(|session| {
                let calls = session.live().filter_map(|call| {
                    let seats = call.participants.iter().map(Seat::of);
                    Some((call.channel.clone()?, seats.collect()))
                });
                calls.collect()
            });
            seats::fill(seats.unwrap_or_default());
        });
        on_change(move || {
            let voices = desk.voices.with(|all| all.keys().cloned().collect());
            seats::speak(voices);
        });
        on_change(move || {
            let present = desk.read(|session| session.call().map(|call| call.id.clone()));
            let joins = desk.loading.get() || desk.read(Session::is_joining) == Some(true);
            let present = present.flatten();
            shell.hold_update(present.is_some() || joins);
            seats::stand(present, joins, desk.off().map(Off::sentence));
        });
        on_change(move || {
            let now = desk.read(|session| {
                let call = session.call()?.id.clone();
                Some((call, session.transcript().cloned()))
            });
            let Some((call, transcript)) = now.flatten() else {
                return;
            };
            let was = desk.written.get_untracked();
            let other = was.as_ref().is_some_and(|(of, _)| *of != call);
            let next = transcript.map(|transcript| (call, transcript));
            if (next.is_some() || other) && next != was {
                desk.written.set(next);
            }
        });
        let wish = rooms::own().wish;
        on_change(move || {
            // Not before this tab has a name for the server.
            if desk.read(|_| ()).is_none() {
                return;
            }
            if let Some((meeting, call)) = wish.get() {
                wish.set(None);
                desk.join(Target::Meeting { meeting, call });
            }
        });
        desk.follow_keys();
        set_interval(move || desk.tick(), TICK);
        // Nobody reads anything in a page that is behind another one.
        let _ = window_event_listener_untyped("visibilitychange", move |_| desk.watch_notice());
        // LiveKit then frees the seat at once and not after a while.
        let _ = window_event_listener_untyped("pagehide", move |_| {
            desk.connections.with_value(|connections| {
                for connection in connections {
                    connection.line.leave();
                }
            });
        });
        desk
    }

    /// Does something for whoever is in a call. Before the first one there is nothing to do.
    fn inside(self, run: impl FnOnce(Inside)) {
        if let Some(kit) = self.kit.get_value() {
            run(kit.inside);
        }
    }

    fn clear(self) {
        self.round.update_value(|round| *round += 1);
        // The first round only begins. In every other one somebody else may be here.
        if self.round.get_value() > 1 {
            rooms::own().wish.set(None);
        }
        self.stream.set_value(None);
        self.session.set_value(None);
        self.written.set(None);
        let connections = self.connections.try_update_value(std::mem::take);
        for connection in connections.into_iter().flatten() {
            connection.line.leave();
        }
        self.tab.set_value(None);
        self.held.set(false);
        self.unseen.set_value(false);
        self.microphone.set_value(None);
        self.stop_writing();
        self.removed.set(vec![]);
        self.quiet_down();
        self.forget_pictures();
        self.forget_troubles();
        self.seen.update(|seen| *seen += 1);
    }

    fn forget_troubles(self) {
        for trouble in [self.trouble, self.silence, self.picture] {
            trouble.set(None);
        }
    }

    /// Forgets who speaks, who is hard to reach and what was shown.
    fn quiet_down(self) {
        self.voices.set(BTreeMap::new());
        self.weak.set(BTreeMap::new());
        self.pictures.set(BTreeMap::new());
        self.shown.set_value(BTreeMap::new());
        self.floating.set_value(None);
        self.asked.set_value(BTreeMap::new());
        self.sharer.set_value(String::new());
    }

    async fn start(self, user: Id) {
        let round = self.round.get_value();
        let (client, turn) = tab().await;
        if self.round.get_value() != round {
            return;
        }
        self.tab.set_value(turn);
        self.session.set_value(Some(Session::new(user, client)));
        self.seen.update(|seen| *seen += 1);
    }

    /// From a new snapshot after every reconnect, and not from the last event. A
    /// server that was started again with calls has no event that says so.
    fn follow(self) {
        let live = self.shell.live();
        let new = live.subscribe(STREAM, move |update| self.hear(update));
        let old = self.stream.try_update_value(|stream| stream.replace(new));
        drop(old);
    }

    fn hear(self, update: &StreamUpdate) {
        match update {
            StreamUpdate::Snapshot { data, .. } => self.hear_all(data),
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => match kind.as_str() {
                "calls" => self.hear_all(data),
                "call" => {
                    if let Some(change) = read::<CallChange>(data) {
                        self.act(|session, now| session.changed(change, now));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn hear_all(self, data: &Value) {
        if let Some(list) = read::<Calls>(data) {
            self.act(|session, now| session.listed(list, now));
        }
    }

    /// Why there are no calls, once that is certain.
    pub fn off(self) -> Option<Off> {
        let switched_on = (self.facts.switched_on)();
        self.read(|session| session.service(switched_on))?.off()
    }

    /// Whether there are calls, and that is certain.
    pub fn is_on(self) -> bool {
        self.read(|session| session.service(None)) == Some(Service::On)
    }

    /// Reads the session, and tracks it.
    pub fn read<T>(self, read: impl FnOnce(&Session) -> T) -> Option<T> {
        self.seen.track();
        self.session
            .with_value(|session| session.as_ref().map(read))
    }

    /// Lets the session decide, then does what it says.
    pub fn act(self, decide: impl FnOnce(&mut Session, u64) -> Vec<Step>) {
        let now = self.shell.live().clock();
        let effects = self
            .session
            .try_update_value(|session| session.as_mut().map(|session| decide(session, now)));
        self.follow_session(effects.flatten().unwrap_or_default());
    }

    /// The same code for everything that is decided.
    fn follow_session(self, effects: Vec<Step>) {
        for effect in effects {
            self.carry_out(effect);
        }
        self.tell_codecs();
        self.forget_arrival();
        self.let_go();
        self.fit_microphone();
        self.fit_share();
        self.fit_writer();
        self.seen.update(|seen| *seen += 1);
    }

    fn tick(self) {
        let now = self.shell.live().clock();
        let effects = self
            .session
            .try_update_value(|session| session.as_mut().map(|session| session.tick(now)));
        let effects = effects.flatten().unwrap_or_default();
        self.clock.set(now);
        self.inside(|inside| (inside.network)(self, now));
        if !effects.is_empty() {
            self.act(|_, _| effects);
        }
        self.watch_notice();
        if let Some(writer) = self.writer.get_value() {
            writer.tick();
        }
    }

    // What a reader does.

    /// Nobody gets a seat before the engine is here.
    pub fn join(self, target: Target) {
        if self.loading.get_untracked() {
            return;
        }
        self.missing.set(false);
        self.unseen.set_value(false);
        self.loading.set(true);
        spawn_local(async move {
            if self.kit.get_value().is_none() {
                self.kit.set_value((self.engine)().await);
            }
            self.loading.set(false);
            if self.kit.get_value().is_some() {
                self.hush(&target);
                self.act(|session, _| session.join(target));
            } else {
                self.missing.set(true);
            }
        });
    }

    /// The same without the camera, only this once. It holds through a question, too.
    pub fn join_unseen(self, target: Target) {
        if !self.loading.get_untracked() {
            self.join(target);
            self.unseen.set_value(true);
        }
    }

    /// Ends the ringing of the call that this leads to. A call can be answered from its own
    /// page and from its channel, too.
    fn hush(self, target: &Target) {
        let now = self.clock.get_untracked();
        let rings = self.read(|session| {
            let mut all = session.incoming(now);
            let found = all.find(|call| match target {
                Target::Call(id) => call.id == *id,
                Target::Channel { id, .. } => call.channel.as_ref() == Some(id),
                Target::Meeting { call: own, .. } => own.as_ref() == Some(&call.id),
            });
            found.map(|call| call.id.clone())
        });
        if let Some(call) = rings.flatten() {
            (self.facts.silence)(&call);
        }
    }

    pub fn mute(self, muted: bool) {
        self.act(|session, _| {
            let mut media = session.media();
            media.muted = muted;
            // Whoever wants to speak also wants to hear the answer.
            media.deafened &= muted;
            session.set_media(media)
        });
        self.follow_media();
    }

    pub fn deafen(self, deafened: bool) {
        self.act(|session, _| {
            let mut media = session.media();
            media.deafened = deafened;
            session.set_media(media)
        });
        self.follow_media();
    }

    /// After a click: tries the microphone again.
    pub fn try_again(self) {
        self.trouble.set(None);
        self.microphone.set_value(None);
        self.fit_microphone();
    }

    /// After a click: lets sound be played.
    pub fn listen_again(self) {
        self.silence.set(None);
        self.each(|line| line.listen());
    }

    /// Asks the server about a call that isn't in the list.
    pub async fn ask(self, call: Id) -> bool {
        match self.shell.http().ask(&GetCall { call }).await {
            Ok(call) => {
                let change = CallChange {
                    id: call.id.clone(),
                    call: Some(call),
                };
                self.act(|session, now| session.changed(change, now));
                true
            }
            Err(_) => false,
        }
    }

    // What the session wants.

    fn each(self, run: impl Fn(&dyn Line)) {
        self.connections.with_value(|connections| {
            for connection in connections {
                run(&*connection.line);
            }
        });
    }

    /// A share goes out in what everyone in the call can show.
    fn tell_codecs(self) {
        self.session.with_value(|session| {
            let Some(call) = session.as_ref().and_then(Session::call) else {
                return;
            };
            self.connections.with_value(|all| {
                for one in all.iter().filter(|one| one.call == call.id) {
                    if *one.codecs.borrow() != call.codecs {
                        one.codecs.borrow_mut().clone_from(&call.codecs);
                        one.line.codecs(call.codecs.clone());
                    }
                }
            });
        });
    }

    fn with_line(self, number: Number, run: impl FnOnce(&Connection)) {
        self.connections.with_value(|connections| {
            if let Some(found) = connections.iter().find(|one| one.number == number) {
                run(found);
            }
        });
    }

    fn follow_media(self) {
        let state = self
            .session
            .with_value(|session| session.as_ref().map(|s| (s.is_quiet(), s.media().deafened)));
        let waits = self.waits_to_talk();
        if let Some((quiet, deaf)) = state {
            self.each(|line| {
                line.mute(Source::Microphone, quiet || waits);
                line.deafen(deaf);
            });
        }
    }

    fn fit_microphone(self) {
        self.inside(|inside| (inside.microphone)(self));
    }

    /// The microphone is off, and is opened anew once somebody is to be heard. Whatever was
    /// begun for it before doesn't count any more.
    fn drop_microphone(self) {
        self.hearing.update_value(|turn| *turn += 1);
        self.microphone.set_value(None);
        self.each(|line| line.stop(Source::Microphone));
        self.trouble.set(None);
    }

    /// Opens the microphone once somebody is to be heard, and not for someone
    /// who joined muted. From then on it stays open, so that unmuting is quick.
    fn fit_microphone_now(self) {
        let state = self.session.with_value(|session| {
            let session = session.as_ref()?;
            let (number, ..) = session.line()?;
            let speaks = session.rights().speak && !session.is_silenced();
            Some((number, speaks, session.media().muted))
        });
        let Some((number, speaks, muted)) = state else {
            return;
        };
        let present = self.microphone.get_value();
        if !speaks {
            // LiveKit doesn't take it any more either.
            if present.is_some() {
                self.drop_microphone();
            }
            return;
        }
        if muted || present == Some(number) {
            return;
        }
        self.hearing.update_value(|turn| *turn += 1);
        let turn = self.hearing.get_value();
        let chosen = self.devices.get_untracked();
        let mut opening = None;
        self.with_line(number, |connection| {
            let wanted = constraints(&chosen.microphone());
            opening = Some(connection.line.microphone(wanted, chosen.filter()));
        });
        let Some(opening) = opening else { return };
        self.microphone.set_value(Some(number));
        spawn_local(async move {
            let opened = opening.await;
            // It can have been moved while the microphone opened.
            let filter = self.devices.with_untracked(Devices::filter);
            if let Some(filter) = filter {
                self.with_line(number, |one| one.line.filter(filter));
            }
            // An older try says nothing about the present one.
            let present = self.microphone.get_value();
            if self.hearing.get_value() != turn || present != Some(number) {
                return;
            }
            let found = opened.err().map(|error| Trouble::of(&error));
            if found.is_some() {
                // The one before would go on being sent, while its owner reads the opposite.
                self.with_line(number, |one| one.line.stop(Source::Microphone));
            }
            self.trouble.set(found);
        });
    }

    /// What the present line says about our own microphone.
    fn voice_is(self, state: Mine) {
        match state {
            Mine::Lost => self.trouble.set(Some(Trouble::Lost)),
            Mine::Refused => {
                let muted = self
                    .session
                    .with_value(|session| session.as_ref().is_none_or(|s| s.media().muted));
                if muted {
                    // Opened again when they unmute.
                    self.microphone.set_value(None);
                } else {
                    self.trouble.set(Some(Trouble::Unknown));
                }
            }
            // What went was the one before.
            Mine::On | Mine::Muted => self.trouble.set(None),
            Mine::Silenced => self.mute(true),
            Mine::Off | Mine::Still => {}
        }
    }

    fn run<C: Command>(self, command: &C, done: impl FnOnce(Option<Value>) + 'static) {
        let args = serde_json::to_value(command).unwrap_or_default();
        self.send(Order::of::<C>(), args, Box::new(done));
    }

    /// The same code for every command.
    fn send(self, order: Order, args: Value, done: Box<dyn FnOnce(Option<Value>)>) {
        let live = self.shell.live();
        spawn_local(async move {
            match live.send(new_id(), order, args).await {
                Ok(output) => done(Some(output)),
                Err(failure) => {
                    self.complain(failure);
                    done(None);
                }
            }
        });
    }

    fn complain(self, failure: Failure) {
        // The page says by itself that nobody is signed in any more.
        if failure.code != Code::SignInRequired {
            self.shell.tell(failure.message);
        }
    }

    /// Begins or ends a share. An end that has no answer is said again, and the person only hears of
    /// that after the last time.
    fn say_share(self, command: ShareScreen) {
        let (live, round) = (self.shell.live(), self.round.get_value());
        spawn_local(async move {
            let args = serde_json::to_value(&command).unwrap_or_default();
            let order = Order::of::<ShareScreen>();
            let (state, mut failure) = match live.send(new_id(), order, args).await {
                Ok(output) => (read::<ShareState>(&output), None),
                Err(failure) => (None, Some(failure)),
            };
            let ShareScreen { share, on, .. } = command;
            if let Some(failure) = failure.take_if(|_| on) {
                self.complain(failure);
            }
            if self.round.get_value() != round {
                return;
            }
            self.act(|session, now| session.share_told(&share, on, state, now));
            let is_unheard =
                |all: &Option<Session>| all.as_ref().is_some_and(Session::is_end_unheard);
            if let Some(failure) = failure.filter(|_| self.session.with_value(is_unheard)) {
                self.complain(failure);
            }
        });
    }

    fn carry_out(self, step: Step) {
        match step {
            Step::Enter {
                ask,
                target,
                takeover,
            } => self.enter_call(ask, target, takeover),
            Step::EnterMeeting {
                ask,
                meeting,
                takeover,
                claim,
            } => {
                let Some(client) = self.client() else { return };
                let command = JoinMeeting {
                    meeting,
                    client,
                    takeover,
                    claim,
                    decodes: decodes(),
                };
                self.enter(&command, meeting_entry, move |session, answer, now| {
                    session.entered_meeting(ask, answer, now)
                });
            }
            Step::Connect(number) => self.inside(|inside| (inside.connect)(self, number)),
            Step::Disconnect(number) => {
                self.with_line(number, |connection| connection.line.leave());
                self.drop_pictures(number);
                self.connections
                    .update_value(|all| all.retain(|one| one.number != number));
                if self.connections.with_value(Vec::is_empty) {
                    self.microphone.set_value(None);
                    self.write_from(None);
                }
                // If the call has only moved, the next line shows the same.
                if !self.goes_on() {
                    self.quiet_down();
                    self.forget_troubles();
                }
            }
            Step::Allow { line, identities } => {
                self.with_line(line, |connection| connection.line.allow(identities));
            }
            Step::Hold(_) => self.follow_media(),
            Step::StopCamera => {
                self.forget_camera();
                self.each(|line| line.stop(Source::Camera));
            }
            Step::StopShare => {
                self.showing.update_value(|turn| *turn += 1);
                self.each(|line| line.stop(Source::Share));
                self.shell.say("Your screen isn't shared any more.");
            }
            Step::SetMedia {
                call,
                generation,
                media,
            } => {
                self.follow_media();
                let is_quiet = media.muted || media.deafened;
                devices::keep_muted(is_quiet.then_some(&call));
                let seat = (call, generation);
                let say = |all: &mut Newest<_, _>| all.say(seat.clone(), media);
                if let Some(media) = self.reports.try_update_value(say).flatten() {
                    self.say_media(seat, media);
                }
            }
            Step::Share {
                call,
                generation,
                share,
                on,
            } => self.say_share(ShareScreen {
                call,
                generation,
                share,
                on,
            }),
            Step::Leave { call, generation } => {
                self.run(&LeaveCall { call, generation }, |_| {});
            }
            Step::Decline(call) => self.run(&DeclineCall { call }, |_| {}),
            Step::Stay { call, generation } => {
                self.run(&StayInCall { call, generation }, |_| {});
            }
            Step::Report { call, generation } => {
                self.run(&ReportConnected { call, generation }, |_| {});
            }
        }
    }

    /// Tells the server, and after its answer whatever has changed since.
    fn say_media(self, seat: (Id, i64), media: Media) {
        let command = SetMedia {
            call: seat.0.clone(),
            generation: seat.1,
            muted: Some(media.muted || media.deafened),
            deafened: Some(media.deafened),
            camera: Some(media.camera),
        };
        let round = self.round.get_value();
        self.run(&command, move |_| {
            let next = self.reports.try_update_value(|all| all.told(&seat));
            if let Some(media) = next.flatten()
                && self.round.get_value() == round
            {
                self.say_media(seat, media);
            }
        });
    }

    /// Asks for a seat, and gives the answer to the session if it is still about the
    /// same account.
    fn enter<C: Command, E: 'static>(
        self,
        command: &C,
        read: fn(&Value) -> Option<E>,
        entered: impl FnOnce(&mut Session, Option<E>, u64) -> Vec<Step> + 'static,
    ) {
        let round = self.round.get_value();
        self.run(command, move |answer| {
            if self.round.get_value() == round {
                let entry = answer.as_ref().and_then(read);
                if answer.is_some() && entry.is_none() {
                    self.shell.tell("The answer couldn't be read. Try again.");
                }
                self.act(|session, now| entered(session, entry, now));
            }
        });
    }

    fn enter_call(self, ask: u32, target: Target, takeover: bool) {
        let Some(client) = self.client() else { return };
        let entered = move |session: &mut Session, entry, now| session.entered(ask, entry, now);
        match target {
            Target::Channel { id, kind } => {
                let command = StartCall {
                    channel: id,
                    kind,
                    ring: None,
                    client,
                    takeover,
                    decodes: decodes(),
                };
                self.enter(&command, entry, entered);
            }
            Target::Call(call) => {
                let command = JoinCall {
                    call,
                    client,
                    takeover,
                    decodes: decodes(),
                };
                self.enter(&command, entry, entered);
            }
            // It comes as `EnterMeeting`.
            Target::Meeting { .. } => {}
        }
    }

    fn client(self) -> Option<Id> {
        self.session
            .with_value(|session| session.as_ref().map(Session::client))
    }

    fn connect_now(self, number: Number) {
        let kit = self.kit.get_value();
        let place = self
            .session
            .with_value(|session| session.as_ref().and_then(Session::line));
        let (Some(kit), Some((_, call, generation))) = (kit, place) else {
            return;
        };
        let line = (kit.line)(Rc::new(Listener { desk: self, number }));
        line.join();
        self.tune(&*line);
        let arrived = call.clone();
        let connection = Connection {
            number,
            call,
            generation,
            line,
            codecs: RefCell::new(vec![VideoCodec::Vp8]),
        };
        self.connections.update_value(|all| all.push(connection));
        self.voices.set(BTreeMap::new());
        self.follow_media();
        self.show_again(number);
        if self.arrived.get_value().as_ref() != Some(&arrived) {
            // What was asked for in the call before isn't for this one.
            self.forget_pictures();
        }
        self.carry_pictures();
        self.arrive(&arrived);
    }

    /// Every connection gets a grant of its own, so the server decides each time.
    async fn grant(self, number: Number) {
        for wait in AGAIN {
            let mut seat = None;
            self.with_line(number, |one| {
                seat = Some((one.call.clone(), one.generation))
            });
            let Some((call, generation)) = seat else {
                return;
            };
            let http = self.shell.http();
            let answer = http.ask(&Plain(GetGrant { call, generation })).await;
            // One for a room that the call has left is no answer.
            let present = |answer: &Granted| {
                self.session.with_value(|session| {
                    let is_behind = |session: &Session| session.is_behind(number, answer);
                    !session.as_ref().is_some_and(is_behind)
                })
            };
            match answer.map(|answer| granted(&answer).filter(present)) {
                Ok(Some(Granted::Grant { grant })) => {
                    let answer = Granted::Grant {
                        grant: grant.clone(),
                    };
                    // First of all: if it is for another room, this line ends here, before
                    // anything is waited for.
                    self.act(|session, _| session.granted(number, &answer));
                    if !self.is_present(number) {
                        return;
                    }
                    // Without a relay it works in most networks.
                    let relay = http.ask(&GetRelay {}).await.ok().flatten();
                    self.with_line(number, |one| {
                        one.line
                            .grant(grant.url, grant.token, relays(relay.as_ref()));
                    });
                    return;
                }
                Ok(Some(answer)) => {
                    self.act(|session, _| session.granted(number, &answer));
                    return;
                }
                Err(failure) if matches!(failure.code, Code::Denied | Code::NotFound) => {
                    self.with_line(number, |one| one.line.refuse());
                    return;
                }
                Ok(None) | Err(_) => pause(Duration::from_secs(wait)).await,
            }
        }
    }

    /// Whether this person is in the call that they came into, over whatever line.
    fn goes_on(self) -> bool {
        let arrived = self.arrived.get_value();
        self.session.with_value(|session| {
            let line = session.as_ref().and_then(Session::line);
            line.is_some_and(|(_, call, _)| Some(call) == arrived)
        })
    }

    /// Whether this line is the one that counts.
    fn is_present(self, number: Number) -> bool {
        self.session.with_value(|session| {
            let line = session.as_ref().and_then(Session::line);
            line.is_some_and(|(line, ..)| line == number)
        })
    }
}

/// Hears one line.
struct Listener {
    desk: Desk,
    number: Number,
}

impl Listener {
    fn level(&self, who: &str, level: f32) {
        if !self.desk.is_present(self.number) {
            return;
        }
        self.desk.voices.update(|voices| {
            if level > 0.0 {
                voices.insert(who.to_owned(), level);
            } else {
                voices.remove(who);
            }
        });
    }
}

impl Page for Listener {
    fn grant(&self) {
        spawn_local(self.desk.grant(self.number));
    }

    fn status(&self, status: Status) {
        let number = self.number;
        match status {
            Status::Now(State::Connected) => {
                self.desk.act(|session, now| session.connected(number, now));
            }
            Status::Now(State::Connecting) => {}
            Status::Now(State::Resuming | State::Restarting) => self.desk.act(|session, _| {
                session.shaken(number);
                vec![]
            }),
            Status::Over(Over::Left) => {}
            Status::Over(over) => {
                let lost = over == Over::Lost;
                self.desk
                    .connections
                    .update_value(|all| all.retain(|one| one.number != number));
                self.desk.drop_pictures(number);
                self.desk
                    .act(|session, now| session.over(number, lost, now));
            }
        }
    }

    fn person(&self, who: &str, here: bool) {
        if !here {
            self.level(who, 0.0);
        }
    }

    // Who is muted comes from the server, with the list of people.
    fn track(&self, _: &str, _: Source, _: Heard) {}

    fn picture(&self, who: &str, source: Source, stream: Option<&MediaStream>) {
        let picture = (who.to_owned(), source == Source::Share);
        self.desk.picture_came(self.number, picture, stream);
    }

    fn own(&self, source: Source, stream: Option<&MediaStream>) {
        let picture = (String::new(), source == Source::Share);
        self.desk.picture_came(self.number, picture, stream);
    }

    fn shaped(&self, is: bool) {
        if self.desk.is_present(self.number) {
            let wanted = self.desk.devices.with_untracked(Devices::filter);
            self.desk.unshaped.set(wanted.is_some() && !is);
        }
    }

    fn voice(&self, stream: Option<&MediaStream>) {
        if self.desk.is_present(self.number) {
            self.desk.write_from(stream);
        }
    }

    fn speaking(&self, who: &str, level: f32) {
        self.level(who, level);
    }

    fn connection(&self, who: &str, quality: u8) {
        if !self.desk.is_present(self.number) {
            return;
        }
        self.desk.weak.update(|weak| {
            // Poor, or lost for now.
            if matches!(quality, 0 | 3) {
                weak.insert(who.to_owned(), 1.0);
            } else {
                weak.remove(who);
            }
        });
    }

    fn mine(&self, source: Source, state: Mine) {
        if !self.desk.is_present(self.number) {
            return;
        }
        if source == Source::Microphone {
            self.desk.voice_is(state);
        } else {
            self.desk.picture_is(source, state);
        }
    }

    fn sound(&self, sound: Sound) {
        if !self.desk.is_present(self.number) {
            return;
        }
        self.desk.silence.set(match sound {
            Sound::Blocked => Some(Trouble::Blocked),
            Sound::Nothing => Some(Trouble::Silent),
            Sound::Plays => None,
        });
    }
}

/// How a channel's call begins.
pub fn of_channel(id: Id) -> Target {
    Target::Channel {
        id,
        kind: CallKind::Voice,
    }
}
