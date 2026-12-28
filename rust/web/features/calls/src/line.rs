//! One connection to a call, behind an interface that a test can fill too.
use crate::desk::{INSIDE, Inside};
use aulora_api::calls::VideoCodec;
use aulora_client_calls::devices::Filter;
use aulora_web_call::{Call, Clerk, Covering, MakeCover, Page, Source, Voice, Writer};
use js_sys::Array;
use std::{pin::Pin, rc::Rc};
use wasm_bindgen::JsValue;

/// What the browser said about a device: whether it is used now, or why not.
pub type Opening = Pin<Box<dyn Future<Output = Result<bool, JsValue>>>>;

/// See `aulora_web_call::Call`, which explains each of these.
pub trait Line {
    fn join(&self);
    fn grant(&self, url: String, token: String, relays: Array);
    fn refuse(&self);
    fn leave(&self);
    fn allow(&self, identities: Vec<String>);
    fn codecs(&self, codecs: Vec<VideoCodec>);
    fn microphone(&self, constraints: JsValue, filter: Option<Filter>) -> Opening;
    fn filter(&self, filter: Filter);
    /// The last is the size and how many pictures there are in a second.
    fn camera(
        &self,
        constraints: JsValue,
        covering: Option<Covering>,
        most: (u32, u32, u32),
    ) -> Opening;
    fn lower(&self, lowered: bool);
    fn share(&self, options: JsValue, rate: u32) -> Opening;
    fn show(&self, who: String, picture: Source, width: u32, height: u32);
    fn hide(&self, who: String, picture: Source);
    fn stop(&self, source: Source);
    fn mute(&self, source: Source, muted: bool);
    fn deafen(&self, deaf: bool);
    fn speaker(&self, id: String);
    fn loudness(&self, loudness: f64);
    fn listen(&self);
}

/// What comes with the engine.
#[derive(Clone, Copy)]
pub struct Kit {
    /// Makes a connection for a listener.
    pub line: fn(Rc<dyn Page>) -> Rc<dyn Line>,
    /// What a call does with it.
    pub inside: Inside,
}
/// Loads it. `None` if that failed. Asking again tries again.
pub type Engine = fn() -> Pin<Box<dyn Future<Output = Option<Kit>>>>;

/// Makes the way of this person's voice into transcripts. A page needs one.
pub type MakeWriter = fn(Rc<dyn Clerk>) -> Rc<dyn Writer>;
/// Loads that, for whoever is in a call with a transcript. `None` if it failed.
pub type Voices = fn() -> Pin<Box<dyn Future<Output = Option<MakeWriter>>>>;

/// Loads what covers the room behind a person. `None` if it failed.
pub type Covers = fn() -> Pin<Box<dyn Future<Output = Option<MakeCover>>>>;

struct Real(Rc<Call>);

impl Line for Real {
    fn join(&self) {
        self.0.join();
    }
    fn grant(&self, url: String, token: String, relays: Array) {
        self.0.grant(url, token, relays);
    }
    fn refuse(&self) {
        self.0.refuse();
    }
    fn leave(&self) {
        self.0.leave();
    }
    fn allow(&self, identities: Vec<String>) {
        self.0.allow(identities);
    }
    fn codecs(&self, codecs: Vec<VideoCodec>) {
        self.0.codecs(codecs);
    }
    fn microphone(&self, constraints: JsValue, filter: Option<Filter>) -> Opening {
        let call = self.0.clone();
        Box::pin(async move {
            match filter {
                Some(filter) => call.filtered(&constraints, filter).await,
                None => call.microphone(&constraints).await,
            }
        })
    }
    fn filter(&self, filter: Filter) {
        self.0.filter(filter);
    }
    fn camera(
        &self,
        constraints: JsValue,
        covering: Option<Covering>,
        (width, height, rate): (u32, u32, u32),
    ) -> Opening {
        let call = self.0.clone();
        Box::pin(async move {
            call.camera(&constraints, width, height, rate, covering)
                .await
        })
    }
    fn lower(&self, lowered: bool) {
        self.0.lower(lowered);
    }
    fn share(&self, options: JsValue, rate: u32) -> Opening {
        let call = self.0.clone();
        Box::pin(async move { call.share(options, rate).await })
    }
    fn show(&self, who: String, picture: Source, width: u32, height: u32) {
        self.0.show(who, picture, width, height);
    }
    fn hide(&self, who: String, picture: Source) {
        self.0.hide(who, picture);
    }
    fn stop(&self, source: Source) {
        self.0.stop(source);
    }
    fn mute(&self, source: Source, muted: bool) {
        self.0.mute(source, muted);
    }
    fn deafen(&self, deaf: bool) {
        self.0.deafen(deaf);
    }
    fn speaker(&self, id: String) {
        self.0.speaker(id);
    }
    fn loudness(&self, loudness: f64) {
        self.0.loudness(loudness);
    }
    fn listen(&self) {
        self.0.listen();
    }
}

fn writer(clerk: Rc<dyn Clerk>) -> Rc<dyn Writer> {
    Voice::new(clerk)
}

/// The real way into transcripts. It is a part of its own too.
pub fn voice() -> MakeWriter {
    writer
}

/// The real engine. It is a part of its own: reach it only from there.
pub fn engine() -> Kit {
    Kit {
        line: |page| Rc::new(Real(Rc::new(Call::new(page, false)))),
        inside: INSIDE,
    }
}
