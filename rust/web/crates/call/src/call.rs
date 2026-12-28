//! What the pages see of a call. Everything here only leaves a message for the
//! engine, so a page may call it from within its own listener.
use crate::{
    engine::Engine,
    js,
    mail::{Event, Mail},
    sending::Capture,
    signal::Source,
};
use core::cell::RefCell;
use js_sys::Array;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, prelude::wasm_bindgen};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    DisplayMediaStreamConstraints, MediaDevices, MediaStream, MediaStreamConstraints,
    MediaStreamTrack, RtcPeerConnection,
};

#[wasm_bindgen]
extern "C" {
    /// What the engine tells a page. The page brings an object with all of
    /// these. A source is `microphone`, `camera`, `share` or `share-sound`.
    pub type Page;

    /// Get a new grant and give it to `Call::grant`, or call `Call::refuse`.
    #[wasm_bindgen(method)]
    pub fn grant(this: &Page);

    /// `connecting`, `connected`, `resuming` or `restarting`. After any other
    /// it is over: `left`, `removed`, `displaced`, `closed`, `refused`, `lost`.
    #[wasm_bindgen(method)]
    pub fn state(this: &Page, state: &str);

    #[wasm_bindgen(method)]
    pub fn person(this: &Page, who: &str, here: bool);

    /// Whether somebody has it `on`, `muted` or `off`.
    #[wasm_bindgen(method)]
    pub fn track(this: &Page, who: &str, source: &str, state: &str);

    /// A picture to show, or that there is none for now.
    #[wasm_bindgen(method)]
    pub fn picture(this: &Page, who: &str, source: &str, stream: Option<&MediaStream>);

    /// 0 is silence.
    #[wasm_bindgen(method)]
    pub fn speaking(this: &Page, who: &str, level: f32);

    /// 0 poor, 1 good, 2 excellent, 3 lost.
    #[wasm_bindgen(method)]
    pub fn connection(this: &Page, who: &str, quality: u8);

    /// Our own: `on`, `muted`, `off`, `lost` when the device went, `refused`
    /// when the server doesn't take it.
    #[wasm_bindgen(method)]
    pub fn mine(this: &Page, source: &str, state: &str);

    /// The browser plays no sound before a click. Then call `Call::listen`.
    #[wasm_bindgen(method)]
    pub fn blocked(this: &Page);
}

#[wasm_bindgen]
pub struct Call {
    mail: Rc<Mail>,
    open: Rc<RefCell<Vec<RtcPeerConnection>>>,
    /// Counts the wishes for each source, so that a slow answer to an old one
    /// is told from the newest.
    wishes: RefCell<[u32; 5]>,
}

fn source(name: &str) -> Result<Source, JsValue> {
    Source::named(name).ok_or_else(|| js_sys::Error::new("There is no such source.").into())
}

fn devices() -> Result<MediaDevices, JsValue> {
    web_sys::window()
        .ok_or(JsValue::UNDEFINED)?
        .navigator()
        .media_devices()
}

fn first(tracks: &Array) -> Option<MediaStreamTrack> {
    let track = tracks.get(0);
    (!track.is_undefined()).then(|| track.unchecked_into())
}

#[wasm_bindgen]
impl Call {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new(page: Page, relay_only: bool) -> Self {
        let mail = Rc::new(Mail::default());
        let open = Rc::default();
        let engine = Engine::new(Rc::clone(&mail), page, relay_only, Rc::clone(&open));
        spawn_local(engine.run());
        Self {
            mail,
            open,
            wishes: RefCell::default(),
        }
    }

    pub fn join(&self) {
        self.mail.push(Event::Join);
    }

    /// `url` is the way to LiveKit, such as `wss://example.test/livekit`. The
    /// relays are what a browser takes as `iceServers`.
    pub fn grant(&self, url: String, token: String, relays: Array) {
        self.mail.push(Event::Grant { url, token, relays });
    }

    pub fn refuse(&self) {
        self.mail.push(Event::Refuse);
    }

    pub fn leave(&self) {
        self.mail.push(Event::Leave);
    }

    /// The identities that the call has. Nobody else is heard or seen.
    pub fn allow(&self, identities: Vec<String>) {
        self.mail.push(Event::Allow(identities));
    }

    /// Shows somebody's `camera` or `share`, in the pixels that the tile has.
    /// 0 is for a tile that is out of sight. The sound of a share goes on then.
    pub fn show(&self, who: String, picture: &str, width: u32, height: u32) -> Result<(), JsValue> {
        let source = source(picture)?;
        let size = (width > 0 && height > 0).then_some((width, height));
        self.mail.push(Event::Show { who, source, size });
        Ok(())
    }

    pub fn hide(&self, who: String, picture: &str) -> Result<(), JsValue> {
        let source = source(picture)?;
        self.mail.push(Event::Hide { who, source });
        Ok(())
    }

    fn wish(&self, source: Source) -> u32 {
        let mut wishes = self.wishes.borrow_mut();
        let wish = &mut wishes[source as usize];
        *wish += 1;
        *wish
    }

    /// Whether somebody still wants what the browser gave after a while.
    fn is_newest(&self, source: Source, wish: u32) -> bool {
        self.wishes.borrow()[source as usize] == wish && !self.mail.is_closed()
    }

    /// Sends from a microphone, or changes to it. Takes what a browser takes as
    /// `audio`. The answer is false if it was no longer wanted, and an error of
    /// the browser if it gave none.
    pub async fn microphone(&self, constraints: JsValue) -> Result<bool, JsValue> {
        let wish = self.wish(Source::Microphone);
        let options = MediaStreamConstraints::new();
        options.set_audio(&constraints);
        self.open(Source::Microphone, wish, &options, (0, 0, 0))
            .await
    }

    /// The same for a camera. The size is the most that it will ever have.
    pub async fn camera(
        &self,
        constraints: JsValue,
        width: u32,
        height: u32,
        rate: u32,
    ) -> Result<bool, JsValue> {
        let wish = self.wish(Source::Camera);
        let options = MediaStreamConstraints::new();
        options.set_video(&constraints);
        self.open(Source::Camera, wish, &options, (width, height, rate))
            .await
    }

    async fn open(
        &self,
        source: Source,
        wish: u32,
        options: &MediaStreamConstraints,
        (width, height, rate): (u32, u32, u32),
    ) -> Result<bool, JsValue> {
        let asked = devices()?.get_user_media_with_constraints(options)?;
        let stream: MediaStream = JsFuture::from(asked).await?.unchecked_into();
        let track = first(&stream.get_tracks()).ok_or(JsValue::UNDEFINED)?;
        let capture = Capture {
            source,
            track,
            width,
            height,
            rate,
            ours: true,
        };
        if !self.is_newest(source, wish) {
            capture.stop();
            return Ok(false);
        }
        self.mail.push(Event::Send(capture));
        Ok(true)
    }

    /// Shares a screen, a window or a tab. Takes what a browser takes for
    /// `getDisplayMedia`, and sends sound only if the browser gives it.
    pub async fn share(&self, options: JsValue, rate: u32) -> Result<bool, JsValue> {
        let wish = self.wish(Source::Share);
        self.wish(Source::ShareSound);
        let options: DisplayMediaStreamConstraints = options.unchecked_into();
        let asked = devices()?.get_display_media_with_constraints(&options)?;
        let stream: MediaStream = JsFuture::from(asked).await?.unchecked_into();
        let track = first(&stream.get_video_tracks()).ok_or(JsValue::UNDEFINED)?;
        // The encoder keeps letters sharp instead of movement smooth.
        js::set(&track, "contentHint", &"detail".into());
        let settings = track.get_settings();
        let (width, height) = (
            js::number(&settings, "width"),
            js::number(&settings, "height"),
        );
        let capture = |source, track| Capture {
            source,
            track,
            width,
            height,
            rate,
            ours: true,
        };
        let picture = capture(Source::Share, track);
        let sound =
            first(&stream.get_audio_tracks()).map(|track| capture(Source::ShareSound, track));
        if !self.is_newest(Source::Share, wish) {
            picture.stop();
            if let Some(sound) = sound {
                sound.stop();
            }
            return Ok(false);
        }
        self.mail.push(Event::Send(picture));
        self.mail
            .push(sound.map_or(Event::Stop(Source::ShareSound), Event::Send));
        Ok(true)
    }

    /// Sends a track that the page made itself, for one that went through a
    /// filter. The page also stops it.
    pub fn send(
        &self,
        name: &str,
        track: MediaStreamTrack,
        width: u32,
        height: u32,
        rate: u32,
    ) -> Result<(), JsValue> {
        let source = source(name)?;
        self.wish(source);
        self.mail.push(Event::Send(Capture {
            source,
            track,
            width,
            height,
            rate,
            ours: false,
        }));
        Ok(())
    }

    /// Turns a device off. Stopping a share stops its sound too.
    pub fn stop(&self, name: &str) -> Result<(), JsValue> {
        let source = source(name)?;
        self.wish(source);
        self.mail.push(Event::Stop(source));
        if source == Source::Share {
            self.wish(Source::ShareSound);
            self.mail.push(Event::Stop(Source::ShareSound));
        }
        Ok(())
    }

    /// Keeps the device but sends nothing. It holds for the next device too.
    pub fn mute(&self, name: &str, muted: bool) -> Result<(), JsValue> {
        let source = source(name)?;
        self.mail.push(Event::Mute { source, muted });
        Ok(())
    }

    /// From 0 to 1, for everything that comes from one person.
    pub fn volume(&self, who: String, volume: f64) {
        self.mail.push(Event::Volume { who, volume });
    }

    pub fn deafen(&self, deaf: bool) {
        self.mail.push(Event::Deafen(deaf));
    }

    /// Where the browser allows it, plays on another speaker.
    pub fn speaker(&self, id: String) {
        self.mail.push(Event::Speaker(id));
    }

    pub fn listen(&self) {
        self.mail.push(Event::Listen);
    }

    /// The peer connections of now, sending and receiving, to measure them.
    #[must_use]
    pub fn connections(&self) -> Array {
        self.open.borrow().iter().collect()
    }
}
