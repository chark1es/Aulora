//! The check of camera and microphone before the call. Nothing is opened until the
//! guest asks for it, and everything is closed again before the call begins.
use crate::{
    choices::{Choices, device},
    dom::{Interval, attribute, button, every, node, on, put, say, text, window},
};
use aulora_client_calls::devices::{BACKGROUNDS, Background, Uncovered};
use aulora_web_call::{Preview, Trouble, is_uncovered, named};
use js_sys::Array;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AnalyserNode, AudioContext, HtmlElement, HtmlMediaElement, HtmlSelectElement, MediaDeviceInfo,
    MediaDeviceKind, MediaDevices, MediaStream, MediaStreamConstraints, MediaStreamTrack,
};

const LOOK: i32 = 100;

struct Check {
    choices: Rc<Choices>,
    video: HtmlElement,
    level: HtmlElement,
    problem: HtmlElement,
    pickers: HtmlElement,
    open: RefCell<Option<MediaStream>>,
    /// The guest's own picture.
    film: RefCell<Option<Preview>>,
    sound: RefCell<Option<(AudioContext, Interval)>>,
    /// Grows with each try, so that a slow answer to an old one is closed again.
    round: Cell<u32>,
    /// They want to know that both work.
    checks: Cell<bool>,
    /// They have turned their camera on, and see first what others would.
    looks: Cell<bool>,
}

/// What can be behind a guest. Their own picture would have to be kept somewhere.
const FIXED: [(&str, &str); 3] = [
    ("room", "My room, as it is"),
    ("light", "My room, a little blurred"),
    ("strong", "My room, blurred"),
];

fn chosen(id: &str) -> Background {
    match id {
        "room" => Background::Room,
        "light" | "strong" => Background::Blur {
            strong: id == "strong",
        },
        _ => Background::Picture(id.to_owned()),
    }
}

fn id(background: &Background) -> &str {
    match background {
        Background::Room => "room",
        Background::Blur { strong: false } => "light",
        Background::Blur { strong: true } => "strong",
        Background::Picture(id) => id,
    }
}

fn devices() -> Option<MediaDevices> {
    window().navigator().media_devices().ok()
}

fn has_devices() -> bool {
    devices().is_some_and(|devices| !devices.is_undefined())
}

fn stop(stream: &MediaStream) {
    for track in stream.get_tracks() {
        track.unchecked_into::<MediaStreamTrack>().stop();
    }
}

async fn open(options: &MediaStreamConstraints) -> Result<MediaStream, JsValue> {
    let devices = devices().ok_or(JsValue::UNDEFINED)?;
    let asked = devices.get_user_media_with_constraints(options)?;
    Ok(JsFuture::from(asked).await?.unchecked_into())
}

/// Returns what ends it.
pub fn check(place: &HtmlElement, choices: &Rc<Choices>) -> Box<dyn FnOnce()> {
    let video = node("video", "mirror");
    for name in ["autoplay", "playsinline", "hidden"] {
        attribute(&video, name, "");
    }
    attribute(&video, "role", "img");
    attribute(
        &video,
        "aria-label",
        "Your camera, which nobody else sees yet",
    );
    let level = node("meter", "");
    attribute(&level, "aria-label", "Microphone level");
    level.set_hidden(true);
    let problem = node("p", "problem");
    attribute(&problem, "role", "alert");
    let check = Rc::new(Check {
        choices: Rc::clone(choices),
        video,
        level,
        problem,
        pickers: node("div", "inline"),
        open: RefCell::default(),
        film: RefCell::default(),
        sound: RefCell::default(),
        round: Cell::new(0),
        checks: Cell::new(false),
        looks: Cell::new(false),
    });
    let switch = |name: &str, chosen: fn(&Choices) -> &Cell<bool>| {
        let toggle = node("label", "toggle");
        let input = node("input", "");
        attribute(&input, "type", "checkbox");
        let input: web_sys::HtmlInputElement = input.unchecked_into();
        input.set_checked(chosen(choices).get());
        put(&toggle, &[&input, &text("span", "", name)]);
        let (check, box_) = (Rc::clone(&check), input.clone());
        on(&input, "change", move |_| {
            chosen(&check.choices).set(box_.checked());
            check.looks.set(check.choices.camera.get());
            check.again();
        });
        toggle
    };
    let microphone = switch("Join with my microphone on", |choices| &choices.microphone);
    let camera = switch("Join with my camera on", |choices| &choices.camera);
    let behind = named("cover-program").map(|_| check.background());
    let behind = behind.unwrap_or_else(|| {
        let none = node("div", "");
        none.set_hidden(true);
        none
    });
    let begins = Rc::clone(&check);
    let begin = button("Check camera and microphone", "button", move || {
        begins.checks.set(true);
        begins.again();
    });
    if !has_devices() {
        say(
            &check.problem,
            "This browser can't use a camera or microphone here. You can join and listen.",
        );
        begin.set_hidden(true);
    }
    put(
        place,
        &[
            &text("h2", "", "Camera and microphone"),
            &microphone,
            &camera,
            &behind,
            &begin,
            &check.problem,
            &check.video,
            &check.level,
            &check.pickers,
        ],
    );
    Box::new(move || check.end())
}

impl Check {
    fn end(&self) {
        self.round.set(self.round.get() + 1);
        if let Some(stream) = self.open.take() {
            stop(&stream);
        }
        self.film.take();
        if let Some((context, _)) = self.sound.take() {
            let _ = context.close();
        }
        self.video
            .unchecked_ref::<HtmlMediaElement>()
            .set_src_object(None);
        self.video.set_hidden(true);
        self.level.set_hidden(true);
    }

    /// Opens what is chosen now, if the guest wanted a check at all.
    fn again(self: &Rc<Self>) {
        // It has been said that there are none.
        if !has_devices() {
            return;
        }
        self.end();
        say(&self.problem, "");
        if self.checks.get() || self.looks.get() {
            spawn_local(Rc::clone(self).look(self.round.get()));
        }
    }

    async fn look(self: Rc<Self>, round: u32) {
        let is_old = || self.round.get() != round;
        if self.checks.get() && self.choices.microphone.get() {
            let options = MediaStreamConstraints::new();
            options.set_audio(&device(&self.choices.microphone_id.borrow()));
            match open(&options).await {
                Ok(stream) if is_old() => return stop(&stream),
                Ok(stream) => self.hear(stream),
                Err(error) => say(&self.problem, Trouble::of(&error).words().0),
            }
        }
        if self.choices.camera.get() && !is_old() {
            let found = self.film(round).await;
            // Whatever has come is closed again, because it is dropped.
            if is_old() {
                return;
            }
            match found {
                Ok(film) => {
                    let video: &HtmlMediaElement = self.video.unchecked_ref();
                    video.set_muted(true);
                    video.set_src_object(film.stream());
                    self.video.set_hidden(false);
                    *self.film.borrow_mut() = Some(film);
                }
                Err(error) if is_uncovered(&error) => {
                    say(&self.problem, Uncovered::Failed.sentence());
                }
                Err(error) => say(&self.problem, Trouble::of(&error).picture_words().0),
            }
        }
        // They have names only once one of them was allowed.
        if !is_old() {
            self.list().await;
        }
    }

    async fn film(self: &Rc<Self>, round: u32) -> Result<Preview, JsValue> {
        let check = Rc::downgrade(self);
        let told = move |why: Uncovered| {
            let check = check.clone();
            // Not at once: what says it would be gone while it still speaks.
            spawn_local(async move {
                let check = check.upgrade().filter(|check| check.round.get() == round);
                if let Some(check) = check {
                    check.end();
                    say(&check.problem, why.sentence());
                }
            });
        };
        let covering = self.choices.covering(Rc::new(told)).await?;
        let wanted = device(&self.choices.camera_id.borrow());
        if self.round.get() != round {
            return Err(JsValue::UNDEFINED);
        }
        Preview::open(&wanted, covering).await
    }

    fn background(self: &Rc<Self>) -> HtmlElement {
        let field = node("label", "field");
        let select: HtmlSelectElement = node("select", "").unchecked_into();
        let drawn = BACKGROUNDS.map(|(id, name, _)| (id, name));
        for (id, name) in FIXED.into_iter().chain(drawn) {
            let option = text("option", "", name);
            attribute(&option, "value", id);
            put(&select, &[&option]);
        }
        select.set_value(id(&self.choices.background.borrow()));
        let hint = "It is made on this device. Nobody else gets your picture without it, and if it stops working, your camera goes off.";
        put(
            &field,
            &[
                &text("span", "", "Behind me, when my camera is on"),
                &select,
                &text("span", "hint", hint),
            ],
        );
        let (check, picked) = (Rc::clone(self), select.clone());
        on(&select, "change", move |_| {
            *check.choices.background.borrow_mut() = chosen(&picked.value());
            check.again();
        });
        field
    }

    fn hear(&self, stream: MediaStream) {
        let listens = || -> Result<(AudioContext, AnalyserNode), JsValue> {
            let context = AudioContext::new()?;
            let analyser = context.create_analyser()?;
            let source = context.create_media_stream_source(&stream)?;
            source.connect_with_audio_node(&analyser)?;
            Ok((context, analyser))
        };
        if let Ok((context, analyser)) = listens() {
            let level = self.level.clone();
            let mut wave = [0.0_f32; 256];
            let looks = every(LOOK, move || {
                analyser.get_float_time_domain_data(&mut wave);
                let loudest = wave.iter().fold(0.0_f32, |most, one| most.max(one.abs()));
                attribute(&level, "value", &format!("{}", (loudest * 100.0) as u32));
            });
            attribute(&self.level, "max", "100");
            self.level.set_hidden(false);
            *self.sound.borrow_mut() = Some((context, looks));
        }
        *self.open.borrow_mut() = Some(stream);
    }

    async fn list(self: &Rc<Self>) {
        let Some(asked) = devices().and_then(|all| all.enumerate_devices().ok()) else {
            return;
        };
        let Ok(found) = JsFuture::from(asked).await else {
            return;
        };
        let found: Vec<MediaDeviceInfo> = found
            .unchecked_into::<Array>()
            .iter()
            .map(JsCast::unchecked_into)
            .collect();
        self.pickers.set_text_content(None);
        let choices = &self.choices;
        for (name, kind, chosen) in [
            (
                "Microphone",
                MediaDeviceKind::Audioinput,
                &choices.microphone_id,
            ),
            ("Camera", MediaDeviceKind::Videoinput, &choices.camera_id),
        ] {
            let some: Vec<_> = found.iter().filter(|one| one.kind() == kind).collect();
            if some.len() < 2 {
                continue;
            }
            let field = node("label", "field");
            let select: HtmlSelectElement = node("select", "").unchecked_into();
            let own = text("option", "", "The browser's choice");
            attribute(&own, "value", "");
            put(&select, &[&own]);
            for one in some {
                let option = text("option", "", &one.label());
                attribute(&option, "value", &one.device_id());
                put(&select, &[&option]);
            }
            select.set_value(&chosen.borrow());
            put(&field, &[&text("span", "", name), &select]);
            put(&self.pickers, &[&field]);
            let (check, picked) = (Rc::clone(self), select.clone());
            on(&select, "change", move |_| {
                let id = match kind {
                    MediaDeviceKind::Videoinput => &check.choices.camera_id,
                    _ => &check.choices.microphone_id,
                };
                *id.borrow_mut() = picked.value();
                check.again();
            });
        }
    }
}
