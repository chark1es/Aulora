//! What the pages see of a call. Everything here only leaves a message for the
//! engine, so a page may call it from within its own listener.
use crate::{
    engine::Engine,
    filter::{network, shape},
    hearing::Sound,
    js,
    mail::{Event, Mail},
    peer,
    plan::{Over, State},
    sending::{Camera, Capture, Covering, Filmed},
    signal::Source,
};
use aulora_api::calls::VideoCodec;
use aulora_client_calls::devices::Filter;
use core::cell::RefCell;
use js_sys::Array;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    DisplayMediaStreamConstraints, MediaDevices, MediaStream, MediaStreamConstraints,
    MediaStreamTrack, RtcPeerConnection, RtcRtpSender,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Now(State),
    /// Nothing follows. Every device that the engine opened is off.
    Over(Over),
}

/// Somebody else's. A picture that is muted is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    On,
    Muted,
    Off,
}

/// Our own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mine {
    On,
    Muted,
    Off,
    /// The device went, or the share was ended in the browser's own bar.
    Lost,
    /// The camera is on and gives no pictures, also after it was opened again. `On`
    /// follows if it does later.
    Still,
    /// The server doesn't take it, or not any more. Nothing of it is sent.
    Refused,
    /// The server has muted the microphone. It stays so until its owner unmutes it.
    Silenced,
}

/// What the engine tells a page.
pub trait Page {
    /// Get a new grant and give it to [`Call::grant`], or call [`Call::refuse`].
    fn grant(&self);
    fn status(&self, status: Status);
    fn person(&self, who: &str, here: bool);
    fn track(&self, who: &str, source: Source, state: Track);
    /// A picture to show, or that there is none for now.
    fn picture(&self, who: &str, source: Source, stream: Option<&MediaStream>);
    /// Our own camera or screen as it is sent, or that there is none now. There can
    /// be a new one while it is on.
    fn own(&self, _source: Source, _stream: Option<&MediaStream>) {}
    /// Our microphone for as long as it goes into the call, or that it doesn't now. It isn't said
    /// while the server hasn't taken it or the connection for it doesn't work, although the device
    /// is open. A muted one goes into the call as silence.
    fn voice(&self, _stream: Option<&MediaStream>) {}
    /// Whether the microphone goes through the filter that was asked for.
    fn shaped(&self, _is: bool) {}
    /// 0 is silence. It is also told of ourselves.
    fn speaking(&self, who: &str, level: f32);
    /// 0 poor, 1 good, 2 excellent, 3 lost.
    fn connection(&self, who: &str, quality: u8);
    fn mine(&self, source: Source, state: Mine);
    /// Whether what arrives is played. If it isn't, say so, and call
    /// [`Call::listen`] after a click.
    fn sound(&self, sound: Sound);
}

pub struct Call {
    mail: Rc<Mail>,
    open: Rc<RefCell<Vec<RtcPeerConnection>>>,
    /// Counts the wishes for each source, so that a slow answer to an old one
    /// is told from the newest.
    wishes: RefCell<[u32; 5]>,
    /// The tracks that the page made itself. They are not ours to stop.
    lent: RefCell<Vec<String>>,
}

fn devices() -> Result<MediaDevices, JsValue> {
    web_sys::window()
        .ok_or(JsValue::UNDEFINED)?
        .navigator()
        .media_devices()
}

/// The track of one device.
pub async fn opened(options: &MediaStreamConstraints) -> Result<MediaStreamTrack, JsValue> {
    let asked = devices()?.get_user_media_with_constraints(options)?;
    let stream: MediaStream = JsFuture::from(asked).await?.unchecked_into();
    first(&stream.get_tracks()).ok_or(JsValue::UNDEFINED)
}

/// One relay, in the form that a browser takes as `iceServers`.
#[must_use]
pub fn relays(urls: &[String], username: &str, credential: &str) -> Array {
    let urls: Array = urls.iter().map(|url| JsValue::from_str(url)).collect();
    let server = js::object(&[
        ("urls", urls.into()),
        ("username", username.into()),
        ("credential", credential.into()),
    ]);
    Array::of1(&server)
}

/// What this computer has of `audioinput`, `audiooutput` or `videoinput`: the name that a
/// browser takes as `deviceId`, and the one for people. Before the first device is
/// allowed, it names none.
pub async fn devices_of(kind: &str) -> Vec<(String, String)> {
    let Ok(asked) = devices().and_then(|devices| devices.enumerate_devices()) else {
        return Vec::new();
    };
    let Ok(found) = JsFuture::from(asked).await else {
        return Vec::new();
    };
    let found: Array = found.unchecked_into();
    found
        .iter()
        .filter(|device| js::text(device, "kind") == kind)
        .map(|device| (js::text(&device, "deviceId"), js::text(&device, "label")))
        .filter(|(id, _)| !id.is_empty())
        .collect()
}

/// The cameras of this computer, by the names that a browser takes as `deviceId`.
pub async fn cameras() -> Vec<String> {
    let found = devices_of("videoinput").await;
    found.into_iter().map(|(id, _)| id).collect()
}

/// What this browser can show. The server wants to know when somebody enters.
#[must_use]
pub fn decodes() -> Vec<VideoCodec> {
    let mut codecs = peer::shows();
    // LiveKit gives AV1 to neither Firefox nor Safari, whatever they say.
    if js::browser().0 != "chrome" {
        codecs.retain(|codec| *codec != VideoCodec::Av1);
    }
    codecs
}

fn first(tracks: &Array) -> Option<MediaStreamTrack> {
    let track = tracks.get(0);
    (!track.is_undefined()).then(|| track.unchecked_into())
}

impl Call {
    #[must_use]
    pub fn new(page: Rc<dyn Page>, relay_only: bool) -> Self {
        let mail = Rc::new(Mail::default());
        let open = Rc::default();
        let engine = Engine::new(Rc::clone(&mail), page, relay_only, Rc::clone(&open));
        spawn_local(engine.run());
        Self {
            mail,
            open,
            wishes: RefCell::default(),
            lent: RefCell::default(),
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

    /// Nothing of the devices that we opened goes out any more from this moment on, whatever
    /// the engine is in the middle of. The rest ends as soon as it is done with that. Somebody
    /// can be in the room who has just been put out of the call.
    pub fn leave(&self) {
        for connection in &*self.open.borrow() {
            for sender in connection.get_senders().iter() {
                let sender: RtcRtpSender = sender.unchecked_into();
                let track = sender.track();
                // A track that the page lent us can be in its next call already.
                if let Some(track) = track.filter(|track| !self.lent.borrow().contains(&track.id()))
                {
                    track.stop();
                }
            }
        }
        self.mail.push(Event::Leave);
    }

    /// The identities that the call has. Nobody else is heard or seen.
    pub fn allow(&self, identities: Vec<String>) {
        self.mail.push(Event::Allow(identities));
    }

    /// What everyone in the call can show. A share is sent in the best of them, and in
    /// VP8 until this is said.
    pub fn codecs(&self, codecs: Vec<VideoCodec>) {
        self.mail.push(Event::Codecs(codecs));
    }

    /// Shows somebody's camera or share, in the pixels that the tile has. 0 is
    /// for a tile that is out of sight. The sound of a share goes on then.
    pub fn show(&self, who: String, picture: Source, width: u32, height: u32) {
        let size = (width > 0 && height > 0).then_some((width, height));
        self.mail.push(Event::Show {
            who,
            source: picture,
            size,
        });
    }

    pub fn hide(&self, who: String, picture: Source) {
        self.mail.push(Event::Hide {
            who,
            source: picture,
        });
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
    pub async fn microphone(&self, constraints: &JsValue) -> Result<bool, JsValue> {
        let wish = self.wish(Source::Microphone);
        let options = MediaStreamConstraints::new();
        options.set_audio(constraints);
        let heard = Filmed {
            track: opened(&options).await?,
            shaper: None,
        };
        self.take(wish, heard, None, (0, 0, 0))
    }

    /// The same through a filter, or without it if this browser has none.
    pub async fn filtered(&self, constraints: &JsValue, filter: Filter) -> Result<bool, JsValue> {
        let wish = self.wish(Source::Microphone);
        let options = MediaStreamConstraints::new();
        options.set_audio(constraints);
        let network = if filter.network {
            network().await
        } else {
            None
        };
        // Two in a row would make a voice hollow. Without ours the browser's own stays.
        let own = |on: bool| js::set(constraints, "noiseSuppression", &on.into());
        if network.is_some() {
            own(false);
        }
        let mut raw = opened(&options).await?;
        let mut shaped = shape(&raw, filter, network.as_ref(), &self.mail).await;
        if network.is_some() && shaped.is_none() {
            raw.stop();
            own(true);
            raw = opened(&options).await?;
            shaped = shape(&raw, filter, None, &self.mail).await;
        }
        let (track, shaper) = shaped.map_or((raw, None), |(made, shaper)| (made, Some(shaper)));
        let capture = Capture {
            source: Source::Microphone,
            track,
            width: 0,
            height: 0,
            rate: 0,
            ours: true,
            again: None,
            shaper,
        };
        if !self.is_newest(Source::Microphone, wish) {
            capture.stop();
            return Ok(false);
        }
        self.mail.push(Event::Send(capture));
        Ok(true)
    }

    /// Changes the filter of a microphone that has one.
    pub fn filter(&self, filter: Filter) {
        self.mail.push(Event::Filter(filter));
    }

    /// Whether our camera leaves out its largest picture. It holds for the next camera of
    /// this call too.
    pub fn lower(&self, lowered: bool) {
        self.mail.push(Event::Lower(lowered));
    }

    /// The same for a camera. The size is the most that it will ever have. With
    /// `covering`, nobody ever sees the room: if that fails, the camera is off, and the
    /// error is called [`UNCOVERED`](crate::cover::UNCOVERED).
    pub async fn camera(
        &self,
        constraints: &JsValue,
        width: u32,
        height: u32,
        rate: u32,
        covering: Option<Covering>,
    ) -> Result<bool, JsValue> {
        let wish = self.wish(Source::Camera);
        let options = MediaStreamConstraints::new();
        options.set_video(constraints);
        let camera = Camera { options, covering };
        let filmed = camera.film().await?;
        self.take(wish, filmed, Some(camera), (width, height, rate))
    }

    /// Sends what a device gives, unless something else was wanted in the meantime.
    fn take(
        &self,
        wish: u32,
        filmed: Filmed,
        again: Option<Camera>,
        (width, height, rate): (u32, u32, u32),
    ) -> Result<bool, JsValue> {
        let source = if again.is_some() {
            Source::Camera
        } else {
            Source::Microphone
        };
        let capture = Capture {
            source,
            track: filmed.track,
            width,
            height,
            rate,
            ours: true,
            again,
            shaper: filmed.shaper,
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
            again: None,
            shaper: None,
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
        source: Source,
        track: MediaStreamTrack,
        width: u32,
        height: u32,
        rate: u32,
    ) {
        self.wish(source);
        self.lent.borrow_mut().push(track.id());
        self.mail.push(Event::Send(Capture {
            source,
            track,
            width,
            height,
            rate,
            ours: false,
            again: None,
            shaper: None,
        }));
    }

    /// Turns a device off. Stopping a share stops its sound too.
    pub fn stop(&self, source: Source) {
        self.wish(source);
        self.mail.push(Event::Stop(source));
        if source == Source::Share {
            self.wish(Source::ShareSound);
            self.mail.push(Event::Stop(Source::ShareSound));
        }
    }

    /// Keeps the device but sends nothing. It holds for the next device too.
    pub fn mute(&self, source: Source, muted: bool) {
        self.mail.push(Event::Mute { source, muted });
    }

    /// From 0 to 1, for everything that comes from one person.
    pub fn volume(&self, who: String, volume: f64) {
        self.mail.push(Event::Volume { who, volume });
    }

    /// The same for everybody. It goes with what was said about one.
    pub fn loudness(&self, loudness: f64) {
        self.mail.push(Event::Loudness(loudness));
    }

    pub fn deafen(&self, deaf: bool) {
        self.mail.push(Event::Deafen(deaf));
    }

    /// Where the browser allows it, plays on another speaker. Without a name it is the
    /// system's own.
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
