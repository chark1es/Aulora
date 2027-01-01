//! The call as a guest has it: everyone with their picture, a microphone, a camera,
//! and the way out. The rules are those of `aulora-client-calls`, as in the client.
use crate::{
    choices::{Choices, device},
    dom::{
        Interval, Screen, attribute, button, document, duration, every, node, on, pause, put, say,
        text, window,
    },
    part::{Entry, Running},
};
use aulora_api::{
    Code, Id,
    calls::{Granted, Media, Relay, SeatState},
    guests::{GuestMedia, GuestOptOut, GuestPerson, GuestRoom, GuestTicket, path},
    read,
    transcripts::AudioTicket,
};
use aulora_client_calls::{
    Effect, Link, Session,
    devices::{Background, Uncovered},
    guest,
    newest::Newest,
    scribe::{Refusal, Scribing},
    stage::{Kind, Pointer, Stage, Tile},
};
use aulora_web_call::{
    Call, Clerk, Mine, Over, Page, Sound, Source, State, Status, Track, Trouble, Voice, Writer,
    cameras, is_uncovered, notice_is_seen, relays,
};
use aulora_web_client::Http;
use js_sys::Array;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{EventTarget, HtmlElement, HtmlMediaElement, MediaStream, PointerEvent};

const SECOND: i32 = 1_000;
const CAMERA: (u32, u32, u32) = (1280, 720, 30);
/// A question for a grant is repeated after these pauses.
const AGAIN: [i32; 3] = [1_000, 2_000, 4_000];

/// A place in the window.
type At = (i32, i32);
/// The identity of its owner, and whether it is a screen. One's own has none.
type Picture = (String, bool);

struct View {
    all: HtmlElement,
    video: HtmlElement,
    letter: HtmlElement,
    name: HtmlElement,
    words: HtmlElement,
    front: HtmlElement,
}

struct Ui {
    screen: Screen,
    state: HtmlElement,
    notice: HtmlElement,
    out: HtmlElement,
    again: HtmlElement,
    lost: HtmlElement,
    sound: HtmlElement,
    silence: HtmlElement,
    picture: HtmlElement,
    news: HtmlElement,
    tiles: HtmlElement,
    mute: HtmlElement,
    camera: HtmlElement,
}

pub struct Room {
    me: Weak<Self>,
    http: Http,
    token: String,
    choices: Rc<Choices>,
    session: RefCell<Session>,
    room: RefCell<GuestRoom>,
    /// Of the call as the session knows it.
    version: Cell<i64>,
    lines: RefCell<Vec<(u32, Rc<Call>)>>,
    /// Which line the microphone was opened for.
    microphone: Cell<Option<u32>>,
    /// The guest's voice on its way into a transcript.
    writer: Rc<Voice>,
    /// What the server last said about it, and how often the guest has decided.
    opted_out: Cell<bool>,
    choice: Cell<u32>,
    /// What the server hears about the microphone and the camera.
    reports: RefCell<Newest<(), GuestMedia>>,
    stage: RefCell<Stage>,
    pointer: Cell<Pointer>,
    views: RefCell<BTreeMap<Tile, View>>,
    /// The tiles as they stand in the page.
    order: RefCell<Vec<Tile>>,
    pictures: RefCell<BTreeMap<Picture, (u32, MediaStream)>>,
    voices: RefCell<Vec<String>>,
    weak: RefCell<Vec<String>>,
    /// Why nobody hears the guest, and why they hear nobody. Both can be so at once.
    sound: Cell<Option<Trouble>>,
    silence: Cell<Option<Trouble>>,
    picture: Cell<Option<Trouble>>,
    /// The camera is off because their room can't be covered.
    uncovered: Cell<Option<Uncovered>>,
    /// Counts each time that the camera goes on or off, to know a late answer.
    filming: Cell<u32>,
    /// It was asked for and isn't here yet.
    opening: Cell<bool>,
    /// They want to be seen, whatever has become of the camera.
    seen_wanted: Cell<bool>,
    /// The same as `filming` for the microphone.
    hearing: Cell<u32>,
    ui: Ui,
    clock: RefCell<Option<Interval>>,
}

fn steady() -> u64 {
    let clock = window().performance();
    clock.map_or(0.0, |clock| clock.now()) as u64
}

/// A bar with what is wrong, and buttons that `draw` puts in.
fn alert() -> HtmlElement {
    let bar = node("p", "notice");
    attribute(&bar, "role", "alert");
    bar.set_hidden(true);
    bar
}

pub fn enter(entry: Entry, view: &Value) -> Option<Rc<dyn Running>> {
    let room = read::<GuestRoom>(view.get("room")?)?;
    let Entry {
        http,
        token,
        choices,
        left,
    } = entry;
    let (session, effects) = guest::enter(&room, steady());
    let made = Rc::new_cyclic(|me: &Weak<Room>| {
        let act = |act: fn(&Room)| {
            let me = me.clone();
            move || {
                if let Some(room) = me.upgrade() {
                    act(&room);
                }
            }
        };
        let screen = Screen::new(room.title.as_deref().unwrap_or("Guest call"));
        let bar = node("section", "call-bar");
        attribute(&bar, "aria-label", "Call");
        let state = node("p", "call-place");
        let mute = button("Mute", "button", act(Room::toggle_microphone));
        let camera = button("Camera", "button", act(Room::toggle_camera));
        let leave = button("Leave", "button danger", left);
        put(&bar, &[&state, &mute, &camera, &leave]);
        let notice = node("p", "notice");
        attribute(&notice, "role", "status");
        // It is hidden for as long as nothing is transcribed.
        attribute(&notice, "data-transcribed", "");
        let out = button("Keep my voice out", "button", act(Room::toggle_opt_out));
        let again = button(
            "Try again",
            "button",
            act(|room| {
                room.writer.again();
                room.draw();
            }),
        );
        put(&notice, &[&node("span", ""), &again, &out]);
        let stage = node("section", "stage");
        attribute(&stage, "aria-label", "Stage");
        // Always as high, so that the button moves nothing.
        let line = node("div", "stage-line");
        let news = button(
            "Show who and what is new",
            "button",
            act(|room| {
                room.stage.borrow_mut().settle();
                room.draw();
            }),
        );
        put(
            &line,
            &[&text("p", "hint", "You're here as a guest"), &news],
        );
        let tiles = node("ul", "seats");
        attribute(&tiles, "role", "list");
        attribute(&tiles, "aria-label", "In the call");
        let points = |target: &EventTarget, kind, act: fn(&mut Pointer, At) -> Option<bool>| {
            let me = me.clone();
            on(target, kind, move |event| {
                let event: &PointerEvent = event.unchecked_ref();
                // A finger is over nothing.
                let is_mouse = event.pointer_type() == "mouse";
                if let Some(room) = me.upgrade().filter(|_| is_mouse) {
                    let at = (event.client_x(), event.client_y());
                    room.point(|pointer| act(pointer, at));
                }
            });
        };
        points(&tiles, "pointerenter", |pointer, _| pointer.enters());
        points(&tiles, "pointerleave", |pointer, _| pointer.leaves());
        points(&window(), "pointermove", Pointer::moves);
        put(&stage, &[&line, &tiles]);
        let (lost, sound, silence, picture) = (alert(), alert(), alert(), alert());
        put(
            &screen.main,
            &[&bar, &notice, &lost, &sound, &silence, &picture, &stage],
        );
        Room {
            me: me.clone(),
            http,
            token,
            choices,
            session: RefCell::new(session),
            room: RefCell::new(room),
            version: Cell::new(1),
            lines: RefCell::default(),
            microphone: Cell::new(None),
            writer: Voice::new(Rc::new(Desk(me.clone()))),
            opted_out: Cell::new(false),
            choice: Cell::new(0),
            reports: RefCell::default(),
            stage: RefCell::default(),
            pointer: Cell::default(),
            views: RefCell::default(),
            order: RefCell::default(),
            pictures: RefCell::default(),
            voices: RefCell::default(),
            weak: RefCell::default(),
            sound: Cell::new(None),
            silence: Cell::new(None),
            picture: Cell::new(None),
            uncovered: Cell::new(None),
            filming: Cell::new(0),
            opening: Cell::new(false),
            seen_wanted: Cell::new(false),
            hearing: Cell::new(0),
            ui: Ui {
                screen,
                state,
                notice,
                out,
                again,
                lost,
                sound,
                silence,
                picture,
                news,
                tiles,
                mute,
                camera,
            },
            clock: RefCell::default(),
        }
    });
    made.ui.screen.show();
    let muted = !made.choices.microphone.get();
    made.act(|session, _| {
        let mut effects = effects;
        let media = Media {
            muted,
            ..session.media()
        };
        effects.extend(session.set_media(media));
        effects
    });
    // Perhaps from before a reload.
    let out = made.room.borrow().opted_out;
    made.fit_opt_out(out);
    made.watch_notice();
    let ticks = Rc::downgrade(&made);
    *made.clock.borrow_mut() = Some(every(SECOND, move || {
        if let Some(room) = ticks.upgrade() {
            room.act(Session::tick);
            room.watch_notice();
            room.writer.tick();
        }
    }));
    // Nobody reads anything in a page that is behind another one.
    let covered = Rc::downgrade(&made);
    on(&window(), "visibilitychange", move |_| {
        if let Some(room) = covered.upgrade() {
            room.watch_notice();
        }
    });
    // The seat is free at once then, and not after a while. A reload comes back.
    let closes = Rc::downgrade(&made);
    on(&window(), "pagehide", move |_| {
        if let Some(room) = closes.upgrade() {
            room.each(Call::leave);
        }
    });
    if made.choices.camera.get() {
        made.open_camera();
    }
    Some(made)
}

impl Running for Room {
    fn hear(&self, view: &Value) {
        let found = view.get("room").and_then(read::<GuestRoom>);
        let Some(room) = found else { return };
        self.version.set(self.version.get() + 1);
        let version = self.version.get();
        self.act(|session, now| guest::follow(session, &room, version, now));
        let out = room.opted_out;
        *self.room.borrow_mut() = room;
        self.fit_opt_out(out);
        self.draw();
        self.watch_notice();
    }

    fn end(&self) {
        self.clock.take();
        self.writer.look(None, false);
        self.each(Call::leave);
        self.lines.borrow_mut().clear();
    }
}

impl Room {
    /// Lets the session decide, does what it says, and shows it.
    fn act(&self, decide: impl FnOnce(&mut Session, u64) -> Vec<Effect>) {
        let effects = decide(&mut self.session.borrow_mut(), steady());
        for effect in effects {
            self.carry_out(effect);
        }
        self.fit_microphone();
        self.fit_writer();
        self.draw();
    }

    fn fit_writer(&self) {
        let (transcript, heard) = {
            let session = self.session.borrow();
            (session.transcript().cloned(), session.is_heard())
        };
        self.writer.look(transcript.as_ref(), heard);
    }

    /// Nothing of the guest's voice leaves before they have had the notice in front of them for
    /// a while.
    fn watch_notice(&self) {
        let seen = notice_is_seen();
        self.act(|session, now| session.sees(seen, now));
        self.writer.sees(seen);
    }

    /// Only news count: an answer can be older than what the guest just chose.
    fn fit_opt_out(&self, out: bool) {
        if self.opted_out.replace(out) != out {
            self.writer.decided(out);
        }
    }

    fn change_media(&self, change: impl FnOnce(&mut Media)) {
        self.act(|session, _| {
            let mut media = session.media();
            change(&mut media);
            session.set_media(media)
        });
    }

    fn each(&self, run: impl Fn(&Call)) {
        for (_, line) in &*self.lines.borrow() {
            run(line);
        }
    }

    fn line(&self, number: u32) -> Option<Rc<Call>> {
        let lines = self.lines.borrow();
        let found = lines.iter().find(|(one, _)| *one == number);
        found.map(|(_, line)| Rc::clone(line))
    }

    /// The line that counts now.
    fn present(&self) -> Option<u32> {
        self.session.borrow().line().map(|(line, ..)| line)
    }

    fn is_present(&self, number: u32) -> bool {
        self.present() == Some(number)
    }

    fn post<T: serde::Serialize + 'static>(&self, path: &'static str, body: T) {
        let (http, token) = (self.http, self.token.clone());
        spawn_local(async move {
            // The next answer to `watch` shows what the server made of it.
            let _ = http.call_as::<SeatState>(&token, path, &body).await;
        });
    }

    /// Tells the server, and after its answer whatever has changed since.
    fn say_media(&self, mut media: GuestMedia) {
        let (me, http, token) = (self.me.clone(), self.http, self.token.clone());
        spawn_local(async move {
            loop {
                let sent = http.call_as::<SeatState>(&token, path::MEDIA, &media);
                let _ = sent.await;
                let Some(room) = me.upgrade() else { return };
                let next = room.reports.borrow_mut().told(&());
                let Some(next) = next else { return };
                media = next;
            }
        });
    }

    fn carry_out(&self, effect: Effect) {
        match effect {
            Effect::Connect(number) => self.connect(number),
            Effect::Disconnect(number) => {
                if let Some(line) = self.line(number) {
                    line.leave();
                }
                self.drop_line(number);
                self.writer.microphone(None);
            }
            Effect::Allow { line, identities } => {
                if let Some(line) = self.line(line) {
                    line.allow(identities);
                }
            }
            Effect::Hold(_) => self.follow_media(),
            Effect::StopCamera => {
                self.forget_camera();
                self.each(|line| line.stop(Source::Camera));
            }
            Effect::SetMedia { media, .. } => {
                self.follow_media();
                let wanted = GuestMedia {
                    muted: Some(media.muted),
                    deafened: None,
                    camera: Some(media.camera),
                };
                let now = self.reports.borrow_mut().say((), wanted);
                if let Some(media) = now {
                    self.say_media(media);
                }
            }
            Effect::Report { .. } => self.post(path::REPORT, ()),
            // A guest shares nothing, and gets in and out through the lobby.
            Effect::StopShare
            | Effect::Share { .. }
            | Effect::Leave { .. }
            | Effect::Enter { .. }
            | Effect::EnterMeeting { .. }
            | Effect::Decline(_)
            | Effect::Stay { .. } => {}
        }
    }

    fn drop_line(&self, number: u32) {
        self.lines.borrow_mut().retain(|(one, _)| *one != number);
        self.pictures
            .borrow_mut()
            .retain(|_, (from, _)| *from != number);
    }

    fn connect(&self, number: u32) {
        let listener = Listener {
            room: self.me.clone(),
            number,
        };
        let line = Rc::new(Call::new(Rc::new(listener), false));
        line.join();
        self.lines.borrow_mut().push((number, line));
        self.voices.borrow_mut().clear();
        self.follow_media();
        let films = self.session.borrow().media().camera;
        if films || self.opening.get() {
            self.open_camera();
        }
    }

    fn follow_media(&self) {
        let quiet = self.session.borrow().is_quiet();
        self.each(|line| line.mute(Source::Microphone, quiet));
    }

    /// Opened once somebody is to be heard, and open from then on.
    fn fit_microphone(&self) {
        let (number, speaks, muted) = {
            let session = self.session.borrow();
            let Some((line, ..)) = session.line() else {
                return;
            };
            let speaks = session.rights().speak && !session.is_silenced();
            (line, speaks, session.media().muted)
        };
        if !speaks && self.microphone.take().is_some() {
            // LiveKit doesn't take it any more either.
            self.hearing.set(self.hearing.get() + 1);
            self.each(|line| line.stop(Source::Microphone));
            self.sound.set(None);
        }
        if !speaks || muted || self.microphone.get() == Some(number) {
            return;
        }
        let (Some(line), Some(room)) = (self.line(number), self.me.upgrade()) else {
            return;
        };
        self.microphone.set(Some(number));
        self.hearing.set(self.hearing.get() + 1);
        let turn = self.hearing.get();
        let wanted = device(&self.choices.microphone_id.borrow());
        spawn_local(async move {
            let opened = line.microphone(&wanted).await;
            // An older try says nothing about the present one.
            if room.hearing.get() != turn || room.microphone.get() != Some(number) {
                return;
            }
            let found = opened.err().map(|error| Trouble::of(&error));
            if found.is_some() {
                // The one before would go on being sent.
                line.stop(Source::Microphone);
            }
            room.sound.set(found);
            room.draw();
        });
    }

    /// Whatever was begun for the camera before doesn't count any more.
    fn film_anew(&self) -> u32 {
        self.forget_camera();
        self.seen_wanted.set(true);
        self.opening.set(true);
        self.filming.get()
    }

    /// Nothing that was begun leads to a picture any more. It says nothing to the line.
    fn forget_camera(&self) {
        self.filming.set(self.filming.get() + 1);
        self.seen_wanted.set(false);
        self.opening.set(false);
    }

    fn open_camera(&self) {
        let (Some(number), Some(room)) = (self.present(), self.me.upgrade()) else {
            return;
        };
        let Some(line) = self.line(number) else {
            return;
        };
        let wanted = camera_wish(&self.choices.camera_id.borrow());
        let turn = self.film_anew();
        let me = self.me.clone();
        let told = move |why| {
            if let Some(room) = me.upgrade() {
                room.uncover(turn, why);
            }
        };
        spawn_local(async move {
            let (width, height, rate) = CAMERA;
            let covering = room.choices.covering(Rc::new(told)).await;
            // Then this says nothing about the camera of now.
            let is_old = || room.filming.get() != turn;
            if is_old() || !room.is_present(number) {
                return;
            }
            let opened = match covering {
                Ok(covering) => line.camera(&wanted, width, height, rate, covering).await,
                Err(error) => Err(error),
            };
            if is_old() {
                return;
            }
            match opened {
                Ok(true) => {
                    room.opening.set(false);
                    room.picture.set(None);
                    room.change_media(|media| media.camera = true);
                }
                // The line has ended.
                Ok(false) => {
                    room.opening.set(false);
                    room.draw();
                }
                Err(error) if is_uncovered(&error) => room.uncover(turn, Uncovered::Failed),
                Err(error) => {
                    // Also the one before, which would go on being sent.
                    room.picture.set(Some(Trouble::of(&error)));
                    room.close_camera();
                }
            }
        });
        self.draw();
    }

    /// The camera goes off at once, and the guest reads why.
    fn uncover(&self, turn: u32, why: Uncovered) {
        if self.filming.get() == turn {
            self.uncovered.set(Some(why));
            self.close_camera();
        }
    }

    fn close_camera(&self) {
        self.forget_camera();
        self.each(|line| line.stop(Source::Camera));
        self.change_media(|media| media.camera = false);
    }

    // What the guest does.

    fn toggle_microphone(&self) {
        let muted = !self.session.borrow().media().muted;
        self.mute(muted);
    }

    fn mute(&self, muted: bool) {
        // It holds for another try too, or whoever muted themselves would be heard again.
        self.choices.microphone.set(!muted);
        self.change_media(|media| media.muted = muted);
        self.follow_media();
    }

    fn toggle_camera(&self) {
        self.picture.set(None);
        self.uncovered.set(None);
        let films = self.session.borrow().media().camera || self.opening.get();
        self.choices.camera.set(!films);
        if films {
            self.close_camera();
        } else {
            self.open_camera();
        }
    }

    fn toggle_opt_out(&self) {
        let is_out = self.writer.state() == Scribing::KeptOut;
        self.writer.keep_out(!is_out);
        self.draw();
    }

    /// The session has given up. The seat is still there, or the lobby would know.
    fn join_again(&self) {
        let (session, mut effects) = guest::enter(&self.room.borrow(), steady());
        let muted = self.session.borrow().media().muted;
        self.version.set(1);
        self.microphone.set(None);
        self.forget_camera();
        *self.session.borrow_mut() = session;
        // As quiet as before.
        self.act(|session, _| {
            let media = Media {
                muted,
                ..session.media()
            };
            effects.extend(session.set_media(media));
            effects
        });
    }

    fn mend_sound(&self) {
        self.sound.set(None);
        self.microphone.set(None);
        self.fit_microphone();
        self.draw();
    }

    fn mend_silence(&self) {
        self.silence.set(None);
        self.each(Call::listen);
        self.draw();
    }

    fn mend_picture(&self) {
        if self.uncovered.take().is_some() {
            *self.choices.background.borrow_mut() = Background::Room;
            self.open_camera();
            self.draw();
            return;
        }
        let was = self.picture.take();
        self.close_camera();
        let turn = self.filming.get();
        let Some(room) = self.me.upgrade() else {
            return;
        };
        spawn_local(async move {
            if was == Some(Trouble::Lost) {
                room.choices.camera_id.borrow_mut().clear();
                if let Some(first) = cameras().await.into_iter().next() {
                    *room.choices.camera_id.borrow_mut() = first;
                }
            } else {
                // One that sends nothing has to be off for a moment.
                pause(500).await;
            }
            // They can have done something about it themselves.
            if room.filming.get() == turn {
                room.open_camera();
            }
        });
    }

    // What is shown.

    /// The pointer does something, over the stage or beside it.
    fn point(&self, act: impl FnOnce(&mut Pointer) -> Option<bool>) {
        let mut pointer = self.pointer.get();
        let held = act(&mut pointer);
        self.pointer.set(pointer);
        if let Some(held) = held {
            self.stage.borrow_mut().hold(held);
            self.draw();
        }
    }

    fn draw(&self) {
        let session = self.session.borrow();
        let room = self.room.borrow();
        let media = session.media();
        let link = match session.link() {
            Some(Link::Up) => {
                let now = js_sys::Date::now() as i64;
                duration((now - room.started_at).max(0) / 1_000)
            }
            Some(Link::Connecting) => "Connecting…".into(),
            Some(Link::Lost) => "Reconnecting…".into(),
            None => String::new(),
        };
        let people = match room.people.len() {
            1 => "only you".into(),
            count => format!("{count} people"),
        };
        say(&self.ui.state, &format!("{link} · {people}"));
        let speaks = session.rights().speak && !session.is_silenced();
        let pressed = |node: &HtmlElement, is: bool| {
            attribute(node, "aria-pressed", if is { "true" } else { "false" });
        };
        pressed(&self.ui.mute, media.muted);
        self.ui.mute.set_hidden(!speaks);
        // While it opens, another press takes that back.
        let opens = self.opening.get();
        pressed(&self.ui.camera, media.camera || opens);
        attribute(
            &self.ui.camera,
            "aria-busy",
            if opens { "true" } else { "false" },
        );
        self.ui.camera.set_hidden(!session.rights().camera);

        let scribing = self.writer.state();
        self.ui.notice.set_hidden(room.transcript.is_none());
        if let Some(words) = self.ui.notice.first_element_child() {
            let words: &HtmlElement = words.unchecked_ref();
            say(words, scribing.sentence().unwrap_or(scribing.tag()));
        }
        pressed(&self.ui.out, scribing == Scribing::KeptOut);
        let can_try_again = matches!(scribing, Scribing::Stopped(why) if why.can_try_again());
        self.ui.again.set_hidden(!can_try_again);

        let lost = ("The connection to the call was lost.", "Join again");
        let lost = session.line().is_none().then_some(lost);
        self.warn(&self.ui.lost, lost, Self::join_again);
        let sound = self.sound.get().map(Trouble::words);
        self.warn(&self.ui.sound, sound, Self::mend_sound);
        let silence = self.silence.get().map(Trouble::words);
        self.warn(&self.ui.silence, silence, Self::mend_silence);
        let uncovered = self.uncovered.get();
        let uncovered = uncovered.map(|why| (why.sentence(), "Turn it on and show my room"));
        let picture = self.picture.get().map(Trouble::picture_words);
        let picture = uncovered.or(picture);
        self.warn(&self.ui.picture, picture, Self::mend_picture);

        let mut stage = self.stage.borrow_mut();
        stage.look(&guest::call(&room, 0), &guest::me());
        self.ui.news.set_hidden(!stage.has_news());
        self.draw_tiles(&stage, &room);
    }

    fn warn(
        &self,
        bar: &HtmlElement,
        trouble: Option<(&'static str, &'static str)>,
        mend: fn(&Self),
    ) {
        let words = trouble.map(|(words, _)| words);
        // Only when it is something else, or it would be read out every second.
        if bar.get_attribute("data-words").as_deref() == Some(words.unwrap_or_default()) {
            return;
        }
        attribute(bar, "data-words", words.unwrap_or_default());
        bar.set_text_content(words);
        bar.set_hidden(words.is_none());
        if let Some((_, name)) = trouble {
            let room = self.me.clone();
            let mends = button(name, "button", move || {
                if let Some(room) = room.upgrade() {
                    mend(&room);
                }
            });
            put(bar, &[&mends]);
        }
    }

    fn draw_tiles(&self, stage: &Stage, room: &GuestRoom) {
        let wanted: Vec<Tile> = stage.places().iter().map(|one| one.tile.clone()).collect();
        let mut views = self.views.borrow_mut();
        let has_front = if stage.front().is_some() {
            "seats has-front"
        } else {
            "seats"
        };
        self.ui.tiles.set_class_name(has_front);
        views.retain(|tile, view| {
            let stays = wanted.contains(tile);
            if !stays {
                view.all.remove();
                self.hide(tile);
            }
            stays
        });
        for tile in &wanted {
            let view = views.entry(tile.clone()).or_insert_with(|| self.view(tile));
            let who = room.people.iter().find(|one| one.identity == tile.identity);
            self.draw_tile(view, tile, who, stage);
        }
        // Moving a node makes its picture blink, so only if something is different.
        if *self.order.borrow() != wanted {
            for tile in &wanted {
                if let Some(view) = views.get(tile) {
                    put(&self.ui.tiles, &[&view.all]);
                }
            }
            *self.order.borrow_mut() = wanted;
        }
    }

    fn view(&self, tile: &Tile) -> View {
        let all = node("li", "seat");
        let video = node("video", "");
        for name in ["autoplay", "playsinline", "hidden"] {
            attribute(&video, name, "");
        }
        attribute(&video, "aria-hidden", "true");
        let letter = node("span", "letter");
        attribute(&letter, "aria-hidden", "true");
        let (name, words) = (node("span", ""), node("span", "hint"));
        let label = node("p", "seat-name");
        put(&label, &[&name, &words]);
        let (room, pinned) = (self.me.clone(), tile.clone());
        let front = button("Put in front", "button", move || {
            if let Some(room) = room.upgrade() {
                room.stage.borrow_mut().pin(&pinned);
                room.draw();
            }
        });
        put(&all, &[&letter, &video, &label, &front]);
        View {
            all,
            video,
            letter,
            name,
            words,
            front,
        }
    }

    fn draw_tile(&self, view: &View, tile: &Tile, who: Option<&GuestPerson>, stage: &Stage) {
        let is_share = tile.kind == Kind::Share;
        let is_left = stage.is_left(tile);
        let is_own = who.is_some_and(|who| who.own);
        // Whoever has left keeps their name for as long as their place.
        if let Some(who) = who {
            let name = match (is_share, who.own, who.guest) {
                (true, ..) => format!("{}'s screen ", who.name),
                (_, true, _) => format!("{} (you) ", who.name),
                (_, _, true) => format!("{} (guest) ", who.name),
                _ => format!("{} ", who.name),
            };
            say(&view.name, &name);
            let letter: String = who.name.chars().take(1).collect();
            say(&view.letter, &letter);
        }
        let speaks = !is_share && self.voices.borrow().contains(&tile.identity);
        let mut words = vec![];
        match who {
            _ if is_left => words.push("Left the call"),
            Some(who) if !is_share => {
                if who.silenced {
                    words.push("Muted by a moderator");
                } else if who.media.deafened {
                    words.push("Deafened");
                } else if who.media.muted {
                    words.push("Muted");
                } else if speaks {
                    words.push("Speaking");
                }
                if self.weak.borrow().contains(&tile.identity) {
                    words.push("Poor connection");
                }
            }
            _ => {}
        }
        say(&view.words, &words.join(", "));
        let mut class = String::from("seat");
        for (name, is) in [
            (" front", stage.front() == Some(tile)),
            (" speaking", speaks),
            (" screen", is_share),
        ] {
            if is {
                class.push_str(name);
            }
        }
        view.all.set_class_name(&class);
        view.front.set_hidden(is_left);
        let pinned = if stage.is_pinned(tile) {
            "true"
        } else {
            "false"
        };
        attribute(&view.front, "aria-pressed", pinned);

        let picture = if is_own {
            (String::new(), is_share)
        } else {
            (tile.identity.clone(), is_share)
        };
        let pictures = self.pictures.borrow();
        let stream = pictures.get(&picture).filter(|_| !is_left);
        let stream = stream.map(|(_, stream)| stream);
        let video: &HtmlMediaElement = view.video.unchecked_ref();
        video.set_muted(true);
        if video.src_object().as_ref() != stream {
            video.set_src_object(stream);
        }
        view.video
            .set_class_name(if is_own { "mirror" } else { "" });
        view.video.set_hidden(stream.is_none());
        view.letter.set_hidden(stream.is_some());
        if !is_own && !is_left {
            self.ask_for(&view.all, tile);
        }
    }

    /// Asks for a picture in the size that it has on the screen. The engine leaves
    /// out what is the same as before.
    fn ask_for(&self, place: &HtmlElement, tile: &Tile) {
        let area = place.get_bounding_client_rect();
        let window = window();
        let side = |side: Result<JsValue, JsValue>| {
            side.ok().and_then(|side| side.as_f64()).unwrap_or_default()
        };
        let is_seen =
            !document().hidden() && area.bottom() > 0.0 && area.top() < side(window.inner_height());
        let ratio = window.device_pixel_ratio();
        let (width, height) = if is_seen {
            (
                (area.width() * ratio) as u32,
                (area.height() * ratio) as u32,
            )
        } else {
            (0, 0)
        };
        let source = source(tile);
        self.each(|line| line.show(tile.identity.clone(), source, width, height));
    }

    fn hide(&self, tile: &Tile) {
        self.each(|line| line.hide(tile.identity.clone(), source(tile)));
    }

    async fn grant(self: Rc<Self>, number: u32) {
        for wait in AGAIN {
            let Some(line) = self.line(number) else {
                return;
            };
            // The shared rules read it with less code than a decoder of its own.
            let answer = self
                .http
                .call_as::<Value>(&self.token, path::GRANT, &())
                .await;
            let answer = answer.map(|answer| aulora_client_calls::granted(&answer));
            // One for a room that the call has left is no answer.
            let present = |answer: &Granted| !self.session.borrow().is_behind(number, answer);
            match answer.map(|answer| answer.filter(present)) {
                Ok(Some(granted)) => {
                    // First of all: if it is for another room, this line ends here, before
                    // anything is waited for.
                    self.act(|session, _| session.granted(number, &granted));
                    if let Granted::Grant { grant } = &granted
                        && self.is_present(number)
                    {
                        // Without a relay it works in most networks.
                        let relay = self
                            .http
                            .call_as::<Option<Relay>>(&self.token, path::RELAY, &())
                            .await;
                        let relays = relay.ok().flatten().map_or_else(Array::new, |relay| {
                            relays(&relay.urls, &relay.username, &relay.credential)
                        });
                        // It can have ended meanwhile, and takes nothing then.
                        line.grant(grant.url.clone(), grant.token.clone(), relays);
                    }
                    return;
                }
                Err(failure) if matches!(failure.code, Code::Denied | Code::NotFound) => {
                    line.refuse();
                    return;
                }
                Ok(None) | Err(_) => pause(wait).await,
            }
        }
    }
}

fn source(tile: &Tile) -> Source {
    match tile.kind {
        Kind::Person => Source::Camera,
        Kind::Share => Source::Share,
    }
}

/// A camera in the size that is sent. Of itself, a browser gives a small one.
fn camera_wish(id: &str) -> JsValue {
    let wish = device(id);
    let wish = if wish.is_object() {
        wish
    } else {
        js_sys::Object::new().into()
    };
    let (width, height, rate) = CAMERA;
    for (name, value) in [("width", width), ("height", height), ("frameRate", rate)] {
        let ideal = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&ideal, &"ideal".into(), &value.into());
        let _ = js_sys::Reflect::set(&wish, &name.into(), &ideal);
    }
    wish
}

/// Asks and tells the server about the guest's voice.
struct Desk(Weak<Room>);

impl Clerk for Desk {
    fn ticket(&self, line: u32, transcript: Id) {
        let Some(room) = self.0.upgrade() else { return };
        spawn_local(async move {
            // By its name: this page can be behind, and the guest has read nothing about
            // another one that runs by now. The next answer to the watch says so.
            let body = GuestTicket { transcript };
            let asked = room.http.call_as(&room.token, path::TICKET, &body);
            let answer: Result<AudioTicket, _> = asked.await;
            let answer = answer.map(|ticket| ticket.token);
            let answer = answer.map_err(|failure| Refusal::of(failure.code));
            room.writer.ticket(line, answer);
        });
    }

    /// Again and again until the server has heard it, or the guest has changed their
    /// mind.
    fn tell(&self, transcript: Id, out: bool) {
        let Some(room) = self.0.upgrade() else { return };
        let choice = room.choice.get() + 1;
        room.choice.set(choice);
        let (me, http, token) = (self.0.clone(), room.http, room.token.clone());
        spawn_local(async move {
            let done = loop {
                let choice_now = me.upgrade().map(|room| room.choice.get());
                if choice_now != Some(choice) {
                    return;
                }
                let body = GuestOptOut {
                    transcript: transcript.clone(),
                    out,
                };
                let sent = http.call_as::<()>(&token, path::OPT_OUT, &body);
                match sent.await {
                    Ok(()) => break true,
                    Err(failure) if failure.code != Code::Unavailable => break false,
                    Err(_) => pause(AGAIN[1]).await,
                }
            };
            if let Some(room) = me.upgrade().filter(|_| !out) {
                room.writer.told(&transcript, done);
            }
        });
    }

    fn changed(&self) {
        // Not at once: this can come while the room is being drawn or changed.
        let room = self.0.clone();
        spawn_local(async move {
            if let Some(room) = room.upgrade() {
                room.draw();
            }
        });
    }
}

/// Hears one line.
struct Listener {
    room: Weak<Room>,
    number: u32,
}

impl Listener {
    /// The room, if this is the line that counts.
    fn present(&self) -> Option<Rc<Room>> {
        let room = self.room.upgrade()?;
        room.is_present(self.number).then_some(room)
    }

    fn picture(&self, picture: Picture, stream: Option<&MediaStream>) {
        let Some(room) = self.room.upgrade() else {
            return;
        };
        {
            let mut all = room.pictures.borrow_mut();
            if let Some(stream) = stream {
                // `stream.clone()` would be the browser's own, with new tracks.
                all.insert(picture, (self.number, Clone::clone(stream)));
            } else if all
                .get(&picture)
                .is_some_and(|(from, _)| *from == self.number)
            {
                all.remove(&picture);
            }
        }
        room.draw();
    }
}

/// Puts a name in a list or takes it out.
fn mark(list: &RefCell<Vec<String>>, who: &str, is: bool) {
    let mut list = list.borrow_mut();
    list.retain(|one| one != who);
    if is {
        list.push(who.to_owned());
    }
}

impl Page for Listener {
    fn grant(&self) {
        if let Some(room) = self.room.upgrade() {
            spawn_local(room.grant(self.number));
        }
    }

    fn status(&self, status: Status) {
        let Some(room) = self.room.upgrade() else {
            return;
        };
        let number = self.number;
        match status {
            Status::Now(State::Connected) => {
                room.act(|session, now| session.connected(number, now));
            }
            Status::Now(State::Connecting) | Status::Over(Over::Left) => {}
            Status::Now(State::Resuming | State::Restarting) => room.act(|session, _| {
                session.shaken(number);
                vec![]
            }),
            Status::Over(over) => {
                room.drop_line(number);
                room.act(|session, now| session.over(number, over == Over::Lost, now));
            }
        }
    }

    fn person(&self, who: &str, here: bool) {
        if !here {
            self.speaking(who, 0.0);
        }
    }

    // Who is muted comes from the server, with the list of people.
    fn track(&self, _: &str, _: Source, _: Track) {}

    fn picture(&self, who: &str, source: Source, stream: Option<&MediaStream>) {
        self.picture((who.to_owned(), source == Source::Share), stream);
    }

    fn own(&self, source: Source, stream: Option<&MediaStream>) {
        self.picture((String::new(), source == Source::Share), stream);
    }

    fn voice(&self, stream: Option<&MediaStream>) {
        if let Some(room) = self.present() {
            room.writer.microphone(stream);
            room.fit_writer();
        }
    }

    fn speaking(&self, who: &str, level: f32) {
        if let Some(room) = self.present() {
            mark(&room.voices, who, level > 0.0);
            room.draw();
        }
    }

    fn connection(&self, who: &str, quality: u8) {
        if let Some(room) = self.present() {
            // Poor, or lost for now.
            mark(&room.weak, who, matches!(quality, 0 | 3));
            room.draw();
        }
    }

    fn mine(&self, source: Source, state: Mine) {
        let Some(room) = self.present() else { return };
        match (source, state) {
            (Source::Microphone, Mine::Lost) => room.sound.set(Some(Trouble::Lost)),
            (Source::Microphone, Mine::Refused) => {
                if room.session.borrow().media().muted {
                    // Opened again when they unmute.
                    room.microphone.set(None);
                } else {
                    room.sound.set(Some(Trouble::Unknown));
                }
            }
            // What went was the one before.
            (Source::Microphone, Mine::On | Mine::Muted) => room.sound.set(None),
            (Source::Microphone, Mine::Silenced) => room.mute(true),
            (Source::Camera, Mine::Still) => room.picture.set(Some(Trouble::Still)),
            // The same. If they have turned it off since, the line says that next.
            (Source::Camera, Mine::On) if room.seen_wanted.get() => {
                room.picture.set(None);
                room.change_media(|media| media.camera = true);
            }
            (Source::Camera, Mine::Lost | Mine::Refused) => {
                // The next one is coming already, as on a phone that has only one at a time.
                if !room.opening.get() {
                    let lost = state == Mine::Lost;
                    room.picture.set(Some(if lost {
                        Trouble::Lost
                    } else {
                        Trouble::Unknown
                    }));
                }
                room.change_media(|media| media.camera = false);
            }
            _ => return,
        }
        room.draw();
    }

    fn sound(&self, sound: Sound) {
        let Some(room) = self.present() else { return };
        room.silence.set(match sound {
            Sound::Blocked => Some(Trouble::Blocked),
            Sound::Nothing => Some(Trouble::Silent),
            Sound::Plays => None,
        });
        room.draw();
    }
}
