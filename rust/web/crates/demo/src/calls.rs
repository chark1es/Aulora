//! Calls over the fake server, with an engine that a test plays. The functions
//! here are what the test calls in the page.
use aulora_api::calls::VideoCodec;
use aulora_client_calls::devices::Uncovered;
use aulora_web_call::{
    Behind, Clerk, Covering, MakeCover, Mine, Over, Page, Sound, Source, State, Status, Told,
    Voice, Writer, codec_name, uncovered,
};
use aulora_web_calls::{
    Covers, Engine, Facts, Filter, INSIDE, Kit, Line, MakeWriter, Opening, Powers, Room, Voices,
    everywhere,
};
use aulora_web_shell::{Draw, Part, Shell, pause};
use js_sys::{Array, Reflect};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use wasm_bindgen::prelude::*;
use web_sys::{AudioContext, MediaStream, OscillatorNode};

struct Played {
    page: Rc<dyn Page>,
    heard: Rc<RefCell<Vec<Value>>>,
}

thread_local! {
    static LINES: RefCell<Vec<Played>> = const { RefCell::new(vec![]) };
    /// The error that the browser gives instead of a microphone.
    static MICROPHONE: RefCell<String> = const { RefCell::new(String::new()) };
    /// The same for a camera or a screen.
    static PICTURE: RefCell<String> = const { RefCell::new(String::new()) };
    /// The browser still asks the reader about each camera.
    static ASKS: Cell<bool> = const { Cell::new(false) };
    /// Kept, or the browser would stop them.
    static TONE: RefCell<Vec<(AudioContext, OscillatorNode)>> = const { RefCell::new(vec![]) };
    static MISSING: Cell<bool> = const { Cell::new(false) };
    /// What becomes of the part for a voice.
    static VOICE_IS: RefCell<String> = const { RefCell::new(String::new()) };
    /// What becomes of the part that covers a room, what it was asked to put there, and who
    /// hears if it stops.
    static COVER_IS: RefCell<String> = const { RefCell::new(String::new()) };
    static COVERS: RefCell<Vec<Value>> = const { RefCell::new(vec![]) };
    static TOLD: RefCell<Option<Told>> = const { RefCell::new(None) };
    /// What the reader may do about others.
    static MODERATES: Cell<Powers> = const { Cell::new(Powers { silences: false, removes: false }) };
    /// Whether the workspace allows a small window, and a camera that is made smaller.
    static ALLOWS: Cell<Option<RwSignal<(bool, bool)>>> = const { Cell::new(None) };
    /// Whether the workspace wants calls.
    static SWITCHED_ON: Cell<bool> = const { Cell::new(true) };
}

struct Fake {
    heard: Rc<RefCell<Vec<Value>>>,
    /// Counts the wishes about the camera. As in the real one, only the newest is sent.
    wishes: Rc<Cell<u32>>,
}

impl Fake {
    fn note(&self, what: Value) {
        self.heard.borrow_mut().push(what);
    }

    fn wish(&self) -> u32 {
        self.wishes.set(self.wishes.get() + 1);
        self.wishes.get()
    }
}

/// `name` is the error that the browser gives, and nothing if it agrees.
fn answer(name: String) -> Opening {
    Box::pin(async move {
        if name.is_empty() {
            return Ok(true);
        }
        let error = js_sys::Error::new("The test says no.");
        error.set_name(&name);
        Err(error.into())
    })
}

impl Line for Fake {
    fn join(&self) {
        self.note(json!(["join"]));
    }
    fn grant(&self, url: String, token: String, relays: Array) {
        self.note(json!(["grant", url, token, relays.length()]));
    }
    fn refuse(&self) {
        self.note(json!(["refuse"]));
    }
    fn leave(&self) {
        self.note(json!(["leave"]));
    }
    fn allow(&self, identities: Vec<String>) {
        self.note(json!(["allow", identities]));
    }
    fn codecs(&self, codecs: Vec<VideoCodec>) {
        let names: Vec<_> = codecs.into_iter().map(codec_name).collect();
        self.note(json!(["codecs", names]));
    }
    fn microphone(&self, wanted: JsValue, filter: Option<Filter>) -> Opening {
        self.note(json!(["microphone"]));
        // Only what isn't usual, so that a test that says nothing about it reads the same.
        let id = Reflect::get(&wanted, &"deviceId".into())
            .and_then(|id| Reflect::get(&id, &"ideal".into()))
            .ok()
            .and_then(|id| id.as_string());
        if let Some(id) = id {
            self.note(json!(["from", id]));
        }
        if let Some(filter) = filter {
            self.filter(filter);
        }
        answer(MICROPHONE.with_borrow(Clone::clone))
    }
    fn camera(
        &self,
        _: JsValue,
        covering: Option<Covering>,
        (width, height, _): (u32, u32, u32),
    ) -> Opening {
        let covered = if covering.is_some() {
            "covered"
        } else {
            "camera"
        };
        self.note(json!([covered, width, height]));
        // What it covers with is asked only for a real camera.
        let (wish, wishes) = (self.wish(), Rc::clone(&self.wishes));
        let heard = Rc::clone(&self.heard);
        let answer = answer(PICTURE.with_borrow(Clone::clone));
        Box::pin(async move {
            while ASKS.get() {
                pause(Duration::from_millis(20)).await;
            }
            answer.await?;
            let is_newest = wishes.get() == wish;
            if is_newest {
                heard.borrow_mut().push(json!(["sends", covered]));
            }
            Ok(is_newest)
        })
    }
    fn lower(&self, lowered: bool) {
        self.note(json!(["lower", lowered]));
    }
    fn share(&self, wanted: JsValue, rate: u32) -> Opening {
        self.note(json!(["share", rate]));
        // Only what isn't usual, like for the microphone.
        let height = Reflect::get(&wanted, &"video".into())
            .and_then(|video| Reflect::get(&video, &"height".into()))
            .and_then(|height| Reflect::get(&height, &"max".into()))
            .ok()
            .and_then(|height| height.as_f64());
        let sound = Reflect::get(&wanted, &"audio".into()).is_ok_and(|sound| sound.is_truthy());
        if height != Some(1080.0) || !sound {
            self.note(json!(["share like", height, sound]));
        }
        answer(PICTURE.with_borrow(Clone::clone))
    }
    fn show(&self, who: String, picture: Source, width: u32, height: u32) {
        self.note(json!(["show", who, picture.name(), width, height]));
    }
    fn hide(&self, who: String, picture: Source) {
        self.note(json!(["hide", who, picture.name()]));
    }
    fn stop(&self, source: Source) {
        if source == Source::Camera {
            self.wish();
        }
        self.note(json!(["stop", source.name()]));
    }
    fn mute(&self, source: Source, muted: bool) {
        self.note(json!(["mute", source.name(), muted]));
    }
    fn deafen(&self, deaf: bool) {
        self.note(json!(["deafen", deaf]));
    }
    fn filter(&self, filter: Filter) {
        self.note(json!(["filter", filter.gain, filter.open > 0.0]));
        if filter.network {
            self.note(json!(["network"]));
        }
    }
    fn speaker(&self, id: String) {
        self.note(json!(["speaker", id]));
    }
    fn loudness(&self, loudness: f64) {
        self.note(json!(["loudness", loudness]));
    }
    fn listen(&self) {
        self.note(json!(["listen"]));
    }
}

/// The real one, which reads the tone and speaks to the fake server.
fn writer(clerk: Rc<dyn Clerk>) -> Rc<dyn Writer> {
    Voice::new(clerk)
}

const KIT: Kit = Kit {
    line: |page| {
        let heard = Rc::new(RefCell::new(vec![]));
        LINES.with_borrow_mut(|lines| {
            lines.push(Played {
                page,
                heard: heard.clone(),
            });
        });
        Rc::new(Fake {
            heard,
            wishes: Rc::default(),
        })
    },
    inside: INSIDE,
};

/// Stands for somebody who speaks without a pause.
fn tone() -> Result<MediaStream, JsValue> {
    let context = AudioContext::new()?;
    let (voice, end) = (
        context.create_oscillator()?,
        context.create_media_stream_destination()?,
    );
    voice.connect_with_audio_node(&end)?;
    voice.start()?;
    let _ = context.resume();
    let stream = end.stream();
    TONE.with_borrow_mut(|tones| tones.push((context, voice)));
    Ok(stream)
}

const VOICE: Voices = || {
    Box::pin(async {
        while VOICE_IS.with_borrow(|is| is == "on its way") {
            pause(Duration::from_millis(20)).await;
        }
        let make: MakeWriter = writer;
        VOICE_IS.with_borrow(|is| is.is_empty()).then_some(make)
    })
};

/// Notes what is put behind the person. The rest is tried with the engine's own trial.
fn cover(behind: Behind, told: Told) -> Covering {
    let what = match behind {
        Behind::Blur { strong } => json!(["blur", strong]),
        Behind::Colors(colors) => json!(["colors", colors]),
        Behind::Picture(address) => json!(["picture", address.len()]),
    };
    COVERS.with_borrow_mut(|covers| covers.push(what));
    TOLD.set(Some(told));
    Rc::new(|raw| {
        raw.stop();
        Box::pin(async { Err(uncovered()) })
    })
}

const COVER: Covers = || {
    Box::pin(async {
        while COVER_IS.with_borrow(|is| is == "on its way") {
            pause(Duration::from_millis(20)).await;
        }
        let make: MakeCover = cover;
        COVER_IS.with_borrow(|is| is.is_empty()).then_some(make)
    })
};
const ENGINE: Engine = || Box::pin(async { (!MISSING.get()).then_some(KIT) });
const EVERYWHERE: Part = || {
    Box::pin(async {
        let draw: Draw = |shell, _| everywhere(shell, DEVICES, SMALL);
        Some(draw)
    })
};

const DEVICES: Part = || {
    Box::pin(async {
        let draw: Draw = |_, _| aulora_web_calls::devices();
        Some(draw)
    })
};

const SMALL: Part = || {
    Box::pin(async {
        let draw: Draw = |_, _| aulora_web_calls::small();
        Some(draw)
    })
};

pub const MODERATE: Part = || {
    Box::pin(async {
        let draw: Draw = |_, _| aulora_web_calls::moderate();
        Some(draw)
    })
};

pub const STAGE: Part = || {
    Box::pin(async {
        let draw: Draw = |_, _| aulora_web_calls::stage();
        Some(draw)
    })
};

pub fn begin(shell: Shell) {
    let facts = Facts {
        person: |id| match id.as_str() {
            "eli" => "Eli Rowan".into(),
            "mira" => "Mira Solen".into(),
            "theo" => "Theo Park".into(),
            other => other.to_owned(),
        },
        channel: |id| {
            let (title, voice, direct) = match id.as_str() {
                "porch" => ("Porch", true, false),
                "mira" => ("Mira Solen", false, true),
                _ => return None,
            };
            Some(Room {
                title: title.into(),
                voice,
                direct,
            })
        },
        switched_on: || Some(SWITCHED_ON.get()),
        owner: || true,
        meeting: |id| (id.as_str() == "planned").then(|| "Trail review".into()),
        invites: |_, _| false,
        invite: |_, _| {},
        powers: |_, _| MODERATES.get(),
        transcribes: || true,
        reads: || true,
        // The demo has no notices, and so nothing that plays a ringtone.
        silence: |_| {},
        declined: |_| {},
        floats: || ALLOWS.get().is_none_or(|allows| allows.get().0),
        lowers: || ALLOWS.get().is_none_or(|allows| allows.get().1),
        text: |id| view! { <p>{format!("What is said in {id}")}</p> }.into_any(),
    };
    ALLOWS.set(Some(RwSignal::new((true, true))));
    aulora_web_calls::know(facts);
    aulora_web_calls::begin(shell, ENGINE, VOICE, COVER);
}

pub fn rail_end(shell: Shell) -> AnyView {
    const RAIL: Part = || {
        Box::pin(async {
            let draw: Draw = |_, _| aulora_web_calls::rail();
            Some(draw)
        })
    };
    aulora_web_calls::rail_end(shell, RAIL)
}

pub fn above(shell: Shell) -> AnyView {
    aulora_web_calls::above(shell, EVERYWHERE)
}

/// What each line was told since the last look.
#[wasm_bindgen]
#[must_use]
pub fn engine_heard() -> String {
    LINES.with_borrow(|lines| {
        let all = lines.iter().map(|line| line.heard.take());
        json!(all.collect::<Vec<_>>()).to_string()
    })
}

/// The next microphones fail with this error, or work if it is empty.
#[wasm_bindgen]
pub fn engine_microphone(error: String) {
    MICROPHONE.set(error);
}

/// The same for the next cameras and screens.
#[wasm_bindgen]
pub fn engine_picture(error: String) {
    PICTURE.set(error);
}

/// Whether the browser still asks about every camera, those of before too.
#[wasm_bindgen]
pub fn engine_asks(asks: bool) {
    ASKS.set(asks);
}

/// Whether loading the engine fails.
#[wasm_bindgen]
pub fn engine_missing(missing: bool) {
    MISSING.set(missing);
}

/// Whether the workspace wants calls. The next news of the server shows it.
#[wasm_bindgen]
pub fn calls_switched(on: bool) {
    SWITCHED_ON.set(on);
}

/// `on its way`, `missing`, or nothing for a part that comes at once.
#[wasm_bindgen]
pub fn voice_is(what: String) {
    VOICE_IS.set(what);
}

/// Turns off what a workspace can turn off in an emergency.
#[wasm_bindgen]
pub fn calls_allowed(floats: bool, lowers: bool) {
    if let Some(allows) = ALLOWS.get() {
        allows.set((floats, lowers));
    }
}

/// The same for the part that covers a room.
#[wasm_bindgen]
pub fn cover_is(what: String) {
    COVER_IS.set(what);
}

/// What was put behind the person so far, as JSON.
#[wasm_bindgen]
pub fn covered_with() -> String {
    COVERS.with_borrow(|covers| json!(covers).to_string())
}

/// The computer can't keep up any more.
#[wasm_bindgen]
pub fn cover_is_slow() {
    if let Some(told) = TOLD.with_borrow(Clone::clone) {
        told(Uncovered::Slow);
    }
}

/// What the reader may do about others from now on. Call it before the page is loaded or
/// before the next news of the server.
#[wasm_bindgen]
pub fn calls_moderated(silences: bool, removes: bool) {
    MODERATES.set(Powers { silences, removes });
}

/// Has a line say something, counted from 0.
#[wasm_bindgen]
pub fn engine_says(line: usize, what: &str, who: &str) {
    let page = LINES.with_borrow(|lines| lines[line].page.clone());
    match what {
        "grant" => page.grant(),
        "connected" => page.status(Status::Now(State::Connected)),
        "resuming" => page.status(Status::Now(State::Resuming)),
        "closed" => page.status(Status::Over(Over::Closed)),
        "lost" => page.status(Status::Over(Over::Lost)),
        "loud" => page.speaking(who, 0.5),
        "silent" => page.speaking(who, 0.0),
        "poor" => page.connection(who, 0),
        "good" => page.connection(who, 1),
        "voice" => page.voice(tone().ok().as_ref()),
        "no voice" => page.voice(None),
        "blocked" => page.sound(Sound::Blocked),
        "nothing" => page.sound(Sound::Nothing),
        "plays" => page.sound(Sound::Plays),
        "unshaped" => page.shaped(false),
        "unplugged" => page.mine(Source::Microphone, Mine::Lost),
        "microphone refused" => page.mine(Source::Microphone, Mine::Refused),
        "microphone on" => page.mine(Source::Microphone, Mine::On),
        "microphone muted" => page.mine(Source::Microphone, Mine::Silenced),
        "camera still" => page.mine(Source::Camera, Mine::Still),
        "camera on" => page.mine(Source::Camera, Mine::On),
        "camera unplugged" => page.mine(Source::Camera, Mine::Lost),
        "share ended" => page.mine(Source::Share, Mine::Lost),
        // Without a track, because only its place on the page is looked at.
        "picture" => page.picture(who, Source::Camera, MediaStream::new().ok().as_ref()),
        "no picture" => page.picture(who, Source::Camera, None),
        "own picture" => page.own(Source::Camera, MediaStream::new().ok().as_ref()),
        "screen" => page.picture(who, Source::Share, MediaStream::new().ok().as_ref()),
        _ => unreachable!("the test says something else: {what}"),
    }
}
