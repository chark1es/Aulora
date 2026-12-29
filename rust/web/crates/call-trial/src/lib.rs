//! The call engine for a page in JavaScript, which is only that of the trial:
//! see `tests/call`. Its names are those of [`aulora_web_call::Call`] and
//! [`aulora_web_call::Page`], where they are explained. Nothing is explained
//! here, because wasm-bindgen writes that into the script.
#![cfg(target_family = "wasm")]
use aulora_api::calls::VideoCodec;
use aulora_web_call::{Filter, Mine, Over, Sound, Source, State, Status, Track, codec_name};
use js_sys::Array;
use std::rc::Rc;
use wasm_bindgen::{JsValue, prelude::wasm_bindgen};
use web_sys::{MediaStream, MediaStreamTrack};

#[wasm_bindgen]
extern "C" {
    pub type Page;
    #[wasm_bindgen(method)]
    fn grant(this: &Page);
    #[wasm_bindgen(method)]
    fn state(this: &Page, state: &str);
    #[wasm_bindgen(method)]
    fn person(this: &Page, who: &str, here: bool);
    #[wasm_bindgen(method)]
    fn track(this: &Page, who: &str, source: &str, state: &str);
    #[wasm_bindgen(method)]
    fn picture(this: &Page, who: &str, source: &str, stream: Option<&MediaStream>);
    #[wasm_bindgen(method)]
    fn speaking(this: &Page, who: &str, level: f32);
    #[wasm_bindgen(method)]
    fn connection(this: &Page, who: &str, quality: u8);
    #[wasm_bindgen(method)]
    fn mine(this: &Page, source: &str, state: &str);
    #[wasm_bindgen(method)]
    fn sound(this: &Page, sound: &str);
    #[wasm_bindgen(method)]
    fn shaped(this: &Page, is: bool);
    #[wasm_bindgen(method)]
    fn voice(this: &Page, goes: bool);
}

struct Listener(Page);

impl aulora_web_call::Page for Listener {
    fn grant(&self) {
        self.0.grant();
    }
    fn status(&self, status: Status) {
        self.0.state(match status {
            Status::Now(State::Connecting) => "connecting",
            Status::Now(State::Connected) => "connected",
            Status::Now(State::Resuming) => "resuming",
            Status::Now(State::Restarting) => "restarting",
            Status::Over(Over::Left) => "left",
            Status::Over(Over::Removed) => "removed",
            Status::Over(Over::Displaced) => "displaced",
            Status::Over(Over::Closed) => "closed",
            Status::Over(Over::Refused) => "refused",
            Status::Over(Over::Lost) => "lost",
        });
    }
    fn person(&self, who: &str, here: bool) {
        self.0.person(who, here);
    }
    fn track(&self, who: &str, source: Source, state: Track) {
        let state = match state {
            Track::On => "on",
            Track::Muted => "muted",
            Track::Off => "off",
        };
        self.0.track(who, source.name(), state);
    }
    fn picture(&self, who: &str, source: Source, stream: Option<&MediaStream>) {
        self.0.picture(who, source.name(), stream);
    }
    fn speaking(&self, who: &str, level: f32) {
        self.0.speaking(who, level);
    }
    fn connection(&self, who: &str, quality: u8) {
        self.0.connection(who, quality);
    }
    fn mine(&self, source: Source, state: Mine) {
        let state = match state {
            Mine::On => "on",
            Mine::Muted => "muted",
            Mine::Off => "off",
            Mine::Lost => "lost",
            Mine::Still => "still",
            Mine::Refused => "refused",
            Mine::Silenced => "silenced",
        };
        self.0.mine(source.name(), state);
    }
    fn shaped(&self, is: bool) {
        self.0.shaped(is);
    }
    fn voice(&self, stream: Option<&MediaStream>) {
        self.0.voice(stream.is_some());
    }
    fn sound(&self, sound: Sound) {
        self.0.sound(match sound {
            Sound::Plays => "plays",
            Sound::Blocked => "blocked",
            Sound::Nothing => "nothing",
        });
    }
}

#[wasm_bindgen]
pub struct Call(aulora_web_call::Call);

fn source(name: &str) -> Result<Source, JsValue> {
    Source::named(name).ok_or_else(|| JsValue::from_str(name))
}

#[wasm_bindgen]
impl Call {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(page: Page, relay_only: bool) -> Self {
        Self(aulora_web_call::Call::new(
            Rc::new(Listener(page)),
            relay_only,
        ))
    }
    pub fn join(&self) {
        self.0.join();
    }
    pub fn grant(&self, url: String, token: String, relays: Array) {
        self.0.grant(url, token, relays);
    }
    pub fn refuse(&self) {
        self.0.refuse();
    }
    pub fn leave(&self) {
        self.0.leave();
    }
    pub fn allow(&self, identities: Vec<String>) {
        self.0.allow(identities);
    }
    pub fn codecs(&self, names: Vec<String>) {
        let named = |codec: &VideoCodec| names.iter().any(|name| name == codec_name(*codec));
        let codecs = VideoCodec::USED.into_iter().filter(named).collect();
        self.0.codecs(codecs);
    }
    pub fn show(&self, who: String, name: &str, width: u32, height: u32) -> Result<(), JsValue> {
        self.0.show(who, source(name)?, width, height);
        Ok(())
    }
    pub fn hide(&self, who: String, name: &str) -> Result<(), JsValue> {
        self.0.hide(who, source(name)?);
        Ok(())
    }
    pub async fn microphone(&self, constraints: JsValue) -> Result<bool, JsValue> {
        self.0.microphone(&constraints).await
    }
    pub async fn filtered(
        &self,
        constraints: JsValue,
        gain: f64,
        open: f64,
        network: bool,
    ) -> Result<bool, JsValue> {
        let filter = Filter {
            gain,
            open,
            network,
        };
        self.0.filtered(&constraints, filter).await
    }
    pub fn filter(&self, gain: f64, open: f64) {
        self.0.filter(Filter {
            gain,
            open,
            network: false,
        });
    }
    pub async fn camera(
        &self,
        constraints: JsValue,
        width: u32,
        height: u32,
        rate: u32,
    ) -> Result<bool, JsValue> {
        self.0.camera(&constraints, width, height, rate, None).await
    }
    pub fn lower(&self, lowered: bool) {
        self.0.lower(lowered);
    }
    pub async fn share(&self, options: JsValue, rate: u32) -> Result<bool, JsValue> {
        self.0.share(options, rate).await
    }
    pub fn send(
        &self,
        name: &str,
        track: MediaStreamTrack,
        width: u32,
        height: u32,
        rate: u32,
    ) -> Result<(), JsValue> {
        self.0.send(source(name)?, track, width, height, rate);
        Ok(())
    }
    pub fn stop(&self, name: &str) -> Result<(), JsValue> {
        self.0.stop(source(name)?);
        Ok(())
    }
    pub fn mute(&self, name: &str, muted: bool) -> Result<(), JsValue> {
        self.0.mute(source(name)?, muted);
        Ok(())
    }
    pub fn volume(&self, who: String, volume: f64) {
        self.0.volume(who, volume);
    }
    pub fn deafen(&self, deaf: bool) {
        self.0.deafen(deaf);
    }
    pub fn speaker(&self, id: String) {
        self.0.speaker(id);
    }
    pub fn listen(&self) {
        self.0.listen();
    }
    #[must_use]
    pub fn connections(&self) -> Array {
        self.0.connections()
    }
}

// In the client this is a part of its own, so it isn't weighed with the engine.
#[cfg(feature = "cover")]
mod covers {
    use super::Call;
    use aulora_web_call::{Behind, Told, cover};
    use js_sys::Function;
    use std::rc::Rc;
    use wasm_bindgen::{JsValue, prelude::wasm_bindgen};

    #[wasm_bindgen]
    impl Call {
        pub async fn covered(
            &self,
            constraints: JsValue,
            what: String,
            told: Function,
        ) -> Result<bool, JsValue> {
            let behind = match what.as_str() {
                "blur" => Behind::Blur { strong: true },
                "colors" => Behind::Colors(["#1e1b4b", "#7c3aed", "#f472b6"]),
                _ => Behind::Picture(what),
            };
            let told: Told = Rc::new(move |why| {
                let _ = told.call1(&JsValue::NULL, &format!("{why:?}").into());
            });
            let covering = cover()(behind, told);
            self.0
                .camera(&constraints, 640, 360, 15, Some(covering))
                .await
        }
    }
}
