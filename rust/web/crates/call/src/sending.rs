//! What we send ourselves.
use crate::{
    call::opened,
    js, layers,
    mail::{Event, Mail},
    peer::{Peer, prefer},
    sdp,
    sight::Eye,
    signal::{Layer, NewTrack, Source, add_track},
};
use aulora_api::calls::VideoCodec;
use aulora_client_calls::devices::Filter;
use js_sys::{Array, Map};
use std::{pin::Pin, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MediaStream, MediaStreamConstraints, MediaStreamTrack, RtcRtpParameters, RtcRtpTransceiver,
    RtcRtpTransceiverDirection,
};

/// What a browser gives up last when there is too little room.
const KEEP: &str = "degradationPreference";

#[wasm_bindgen]
extern "C" {
    type Copied;
    // The browser's own `clone`: another track, which goes on until it is stopped.
    #[wasm_bindgen(method, js_name = clone)]
    fn copy(this: &Copied) -> MediaStreamTrack;
}

/// Another handle to the same device, which goes on until it is stopped itself.
pub fn copied(track: &MediaStreamTrack) -> MediaStreamTrack {
    track.unchecked_ref::<Copied>().copy()
}

/// Makes the track that is sent from the one that a device gives.
pub trait Shaper {
    /// Once this goes, it is off.
    fn source(&self) -> &MediaStreamTrack;
    /// Whether it does everything that was asked for.
    fn is_whole(&self) -> bool {
        true
    }
    fn set(&self, _filter: Filter) {}
}

/// A camera's picture as it is sent.
pub struct Filmed {
    pub track: MediaStreamTrack,
    pub shaper: Option<Box<dyn Shaper>>,
}

type Filming = Pin<Box<dyn Future<Output = Result<Filmed, JsValue>>>>;
/// Takes the camera's own track, and is the only one that has it from then on. If it fails,
/// the camera is off, and nothing was sent.
pub type Covering = Rc<dyn Fn(MediaStreamTrack) -> Filming>;

/// How a camera is opened, and what is done before anybody sees it.
#[derive(Clone)]
pub struct Camera {
    pub options: MediaStreamConstraints,
    pub covering: Option<Covering>,
}

impl Camera {
    pub async fn film(&self) -> Result<Filmed, JsValue> {
        let track = opened(&self.options).await?;
        match &self.covering {
            Some(covering) => covering(track).await,
            None => Ok(Filmed {
                track,
                shaper: None,
            }),
        }
    }
}

/// A track that is to be sent.
pub struct Capture {
    pub source: Source,
    pub track: MediaStreamTrack,
    /// The most that a picture will ever have. 0 for sound.
    pub width: u32,
    pub height: u32,
    pub rate: u32,
    /// We opened the device, so we also close it.
    pub ours: bool,
    /// How to open it again.
    pub again: Option<Camera>,
    pub shaper: Option<Box<dyn Shaper>>,
}

impl Capture {
    pub fn stop(&self) {
        if self.ours {
            self.track.stop();
            self.device().stop();
        }
    }

    /// What isn't sent isn't recorded either, also before a filter.
    pub fn enable(&self, enabled: bool) {
        self.track.set_enabled(enabled);
        self.device().set_enabled(enabled);
    }

    /// What ends when the device is gone.
    fn device(&self) -> &MediaStreamTrack {
        let shaper = self.shaper.as_ref();
        shaper.map_or(&self.track, |shaper| shaper.source())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Waiting,
    /// The server was asked whether we may.
    Asked,
    Offered,
    Live,
}

pub struct Sending {
    pub source: Source,
    pub stage: Stage,
    /// Nothing while the device is off. The track stays known to the server,
    /// so that turning it on again takes no new offer.
    capture: Option<Capture>,
    /// Of a picture. A camera is always in VP8, whose sizes every browser can send.
    pub codec: VideoCodec,
    layers: Vec<Layer>,
    transceiver: Option<RtcRtpTransceiver>,
    pub cid: String,
    pub sid: String,
    /// What the server said about the track. It asks for it after a loss.
    pub info: Vec<u8>,
    /// Whether the device gives pictures.
    pub eye: Eye,
    /// Somebody wants the picture.
    wanted: bool,
    /// The sizes that the server asked for last. Before that, all of them are sent.
    sizes: Option<Vec<(u8, bool)>>,
    /// Without its largest size.
    pub lowered: bool,
    /// The device is being opened again, under this number.
    pub awaits: Option<u32>,
    _ended: Closure<dyn FnMut()>,
}

fn watch(capture: &Capture, mail: &Rc<Mail>) -> Closure<dyn FnMut()> {
    let (source, id, inbox) = (capture.source, capture.track.id(), Rc::clone(mail));
    let ended = Closure::<dyn FnMut()>::new(move || {
        let id = id.clone();
        inbox.push(Event::Ended { source, id });
    });
    capture
        .device()
        .set_onended(Some(ended.as_ref().unchecked_ref()));
    ended
}

impl Sending {
    pub fn new(capture: Capture, mail: &Rc<Mail>) -> Self {
        let Capture {
            source,
            width,
            height,
            rate,
            ..
        } = capture;
        Self {
            source,
            stage: Stage::Waiting,
            codec: VideoCodec::Vp8,
            layers: match source {
                Source::Camera => layers::camera(width, height, rate),
                Source::Share => vec![layers::share(width, height, rate)],
                _ => Vec::new(),
            },
            transceiver: None,
            cid: String::new(),
            sid: String::new(),
            info: Vec::new(),
            eye: Eye::default(),
            wanted: true,
            sizes: None,
            lowered: false,
            awaits: None,
            _ended: watch(&capture, mail),
            capture: Some(capture),
        }
    }

    pub fn is_on(&self) -> bool {
        self.capture.is_some()
    }

    /// What is sent, to show it to whoever sends it.
    pub fn stream(&self) -> Option<MediaStream> {
        let track = &self.capture.as_ref()?.track;
        MediaStream::new_with_tracks(&Array::of1(track)).ok()
    }

    /// The name of what is sent.
    pub fn track(&self) -> Option<String> {
        Some(self.capture.as_ref()?.track.id())
    }

    pub fn is_track(&self, id: &str) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|capture| capture.track.id() == id)
    }

    pub fn is_known(&self) -> bool {
        !self.sid.is_empty()
    }

    pub fn enable(&self, enabled: bool) {
        if let Some(capture) = &self.capture {
            capture.enable(enabled);
        }
    }

    /// Whether everything that was asked for is done to it before it is sent.
    pub fn is_shaped(&self) -> bool {
        let shaper = self.capture.as_ref().and_then(|one| one.shaper.as_ref());
        shaper.is_some_and(|shaper| shaper.is_whole())
    }

    pub fn shape(&self, filter: Filter) {
        if let Some(capture) = &self.capture
            && let Some(shaper) = &capture.shaper
        {
            shaper.set(filter);
        }
    }

    /// Starts over with a new connection.
    pub fn reset(&mut self) {
        self.stage = Stage::Waiting;
        self.sizes = None;
        self.transceiver = None;
        self.sid.clear();
    }

    /// Adds the track to the connection. Returns what asks the server for it. `share`
    /// is the codec for a shared screen.
    pub fn begin(
        &mut self,
        peer: &Peer,
        muted: bool,
        share: VideoCodec,
    ) -> Result<Vec<u8>, JsValue> {
        let capture = self.capture.as_ref().ok_or(JsValue::UNDEFINED)?;
        let is_share = self.source == Source::Share;
        if is_share {
            self.codec = share;
            self.hint(&capture.track);
        }
        let send = |in_steps| peer.send(&capture.track, self.codec, &self.layers, in_steps);
        // Not every browser can leave out pictures of each codec.
        let sent = send(is_share).or_else(|_| send(false))?;
        self.transceiver = Some(sent);
        self.stage = Stage::Asked;
        self.cid = capture.track.id();
        Ok(add_track(&NewTrack {
            cid: &self.cid,
            source: self.source,
            muted,
            width: capture.width,
            height: capture.height,
            codec: self.codec,
            layers: &self.layers,
        }))
    }

    /// The encoder keeps letters sharp instead of movement smooth, or the other way round
    /// for whoever asked for more pictures.
    fn hint(&self, track: &MediaStreamTrack) {
        let hint = if self.moves() { "motion" } else { "detail" };
        js::set(track, "contentHint", &hint.into());
    }

    /// Whether movement counts for more than sharp letters.
    fn moves(&self) -> bool {
        self.layers.iter().any(|layer| layer.rate > 15)
    }

    /// The server may take a picture only in another codec than the one that it was
    /// asked for. Call it before the offer.
    pub fn settle(&mut self, codec: VideoCodec) {
        if codec != self.codec
            && let Some(transceiver) = &self.transceiver
        {
            prefer(transceiver, codec);
            self.codec = codec;
        }
    }

    fn release(&mut self) {
        if let Some(old) = self.capture.take() {
            old.device().set_onended(None);
            old.stop();
        }
    }

    async fn put(&self, track: Option<&MediaStreamTrack>) -> Result<(), JsValue> {
        if let Some(transceiver) = &self.transceiver {
            JsFuture::from(transceiver.sender().replace_track(track)).await?;
        }
        Ok(())
    }

    /// Goes on with another device, without a new offer.
    pub async fn replace(&mut self, capture: Capture, mail: &Rc<Mail>) -> Result<(), JsValue> {
        if self.source == Source::Share {
            // The next screen can have another size, and be shared in another way.
            self.layers = vec![layers::share(capture.width, capture.height, capture.rate)];
            self.hint(&capture.track);
        }
        if let Err(error) = self.put(Some(&capture.track)).await {
            capture.stop();
            return Err(error);
        }
        self.release();
        self._ended = watch(&capture, mail);
        self.capture = Some(capture);
        self.eye = Eye::default();
        self.awaits = None;
        if self.source == Source::Share {
            self.renew().await;
        }
        Ok(())
    }

    /// The device is off, and so is the browser's mark for it.
    pub async fn stop(&mut self) {
        let _ = self.put(None).await;
        self.release();
        self.awaits = None;
    }

    /// Closes the device to open it again. Returns how, and what it was for.
    pub async fn close(&mut self) -> Option<(Camera, u32, u32, u32)> {
        let old = self.capture.as_ref()?;
        let how = (old.again.clone()?, old.width, old.height, old.rate);
        self.stop().await;
        Some(how)
    }

    /// Whether the device should give pictures now, and it would show.
    pub fn is_watched(&self) -> bool {
        self.stage == Stage::Live && self.wanted && self.is_on()
    }

    /// How many pictures the device has given. Not every browser counts them at the
    /// source, but each counts those that it sends.
    pub async fn pictures(&self) -> Option<f64> {
        let asked = self.transceiver.as_ref()?.sender().get_stats();
        let report = JsFuture::from(asked).await.ok()?;
        let (mut given, mut sent) = (None, None);
        report
            .unchecked_ref::<Map>()
            .for_each(&mut |entry: JsValue, _: JsValue| {
                let number = |name| js::get(&entry, name).as_f64();
                match js::text(&entry, "type").as_str() {
                    "media-source" => given = number("frames").or(given),
                    "outbound-rtp" => {
                        let more = number("framesEncoded").unwrap_or_default();
                        sent = Some(sent.unwrap_or_default() + more);
                    }
                    _ => {}
                }
            });
        given.or(sent)
    }

    /// A shared screen loses pictures before it loses its size. Of itself, Firefox
    /// does so only with what its own picker gave, and not with what went through
    /// a filter. Call it before the offer, so that already the first picture is whole.
    pub async fn keep_size(&self) {
        if self.source == Source::Share && !self.moves() {
            self.tell_encoder(|parameters| {
                js::set(parameters, KEEP, &"maintain-resolution".into());
            })
            .await;
        }
    }

    /// The same for another screen on the same track, which can be shared in another way.
    async fn renew(&self) {
        let keep = if self.moves() {
            "balanced"
        } else {
            "maintain-resolution"
        };
        self.tell_encoder(|parameters| {
            js::set(parameters, KEEP, &keep.into());
            let encodings = parameters.get_encodings().unwrap_or_default();
            for (encoding, layer) in encodings.iter().zip(&self.layers) {
                js::set(&encoding, "maxBitrate", &layer.bitrate.into());
                js::set(&encoding, "maxFramerate", &layer.rate.into());
            }
        })
        .await;
    }

    /// A browser that doesn't know something of it goes by the hint on the track.
    async fn tell_encoder(&self, change: impl FnOnce(&RtcRtpParameters)) {
        if let Some(transceiver) = &self.transceiver {
            let sender = transceiver.sender();
            let parameters = sender.get_parameters();
            change(&parameters);
            let _ = JsFuture::from(sender.set_parameters_with_parameters(&parameters)).await;
        }
    }

    /// Ends what is sent, to send the same picture in another codec. LiveKit takes a
    /// track once, so this is a copy with a name of its own.
    pub async fn again(self) -> Option<Capture> {
        let old = self.capture.as_ref()?;
        let capture = Capture {
            source: old.source,
            track: copied(&old.track),
            width: old.width,
            height: old.height,
            rate: old.rate,
            ours: true,
            again: old.again.clone(),
            shaper: None,
        };
        // This stops the original, if it is ours.
        self.withdraw().await;
        Some(capture)
    }

    /// The server doesn't take this track any more.
    pub async fn withdraw(mut self) {
        self.stop().await;
        if let Some(transceiver) = &self.transceiver {
            transceiver.set_direction(RtcRtpTransceiverDirection::Inactive);
        }
    }

    /// How much this sound may take, by the part of the description it is in.
    pub fn rate(&self) -> Option<(String, u32)> {
        let rate = match self.source {
            Source::Microphone => sdp::VOICE,
            Source::ShareSound => sdp::SHARED_SOUND,
            _ => return None,
        };
        Some((self.transceiver.as_ref()?.mid()?, rate))
    }

    /// Sends only the sizes that anybody wants. Firefox goes on sending a size
    /// that is off, so there it becomes as small as it can.
    pub async fn choose(&mut self, sizes: Vec<(u8, bool)>, firefox: bool) {
        self.wanted = sizes.iter().any(|(_, wanted)| *wanted);
        self.sizes = Some(sizes);
        self.fit(firefox).await;
    }

    /// Leaves out the largest size, or not any more.
    pub async fn lower(&mut self, lowered: bool, firefox: bool) {
        if self.lowered != lowered {
            self.lowered = lowered;
            self.fit(firefox).await;
        }
    }

    async fn fit(&self, firefox: bool) {
        let Some(transceiver) = &self.transceiver else {
            return;
        };
        let sender = transceiver.sender();
        let parameters = sender.get_parameters();
        let Some(encodings) = parameters.get_encodings() else {
            return;
        };
        let mut on = match &self.sizes {
            Some(sizes) => layers::wanted(&self.layers, sizes),
            None => vec![true; self.layers.len()],
        };
        if self.lowered {
            on = layers::without_largest(on);
        }
        choose(&encodings, &self.layers, &on, firefox);
        let _ = JsFuture::from(sender.set_parameters_with_parameters(&parameters)).await;
    }
}

fn choose(encodings: &Array, layers: &[Layer], wanted: &[bool], firefox: bool) {
    for ((encoding, layer), &on) in encodings.iter().zip(layers).zip(wanted) {
        js::set(&encoding, "active", &on.into());
        if firefox {
            let (scale, bitrate, rate) = if on {
                (layer.scale, layer.bitrate, layer.rate)
            } else {
                (4.0, 10, 2)
            };
            js::set(&encoding, "scaleResolutionDownBy", &scale.into());
            js::set(&encoding, "maxBitrate", &bitrate.into());
            js::set(&encoding, "maxFramerate", &rate.into());
        }
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.release();
    }
}
