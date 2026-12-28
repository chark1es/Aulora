//! One of the two peer connections: one sends and one receives.
use crate::{
    js,
    mail::{Event, Mail},
    sdp,
    signal::{self, Layer, Relay},
};
use aulora_api::calls::VideoCodec;
use js_sys::{Array, JSON};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MediaStream, MediaStreamTrack, RtcConfiguration, RtcIceCandidateInit, RtcIceTransportPolicy,
    RtcOfferOptions, RtcPeerConnection, RtcPeerConnectionIceEvent, RtcPeerConnectionState,
    RtcRtpCapabilities, RtcRtpReceiver, RtcRtpSender, RtcRtpTransceiver, RtcSdpType,
    RtcSessionDescription, RtcSessionDescriptionInit, RtcSignalingState, RtcTrackEvent,
};

// The same calls as in web-sys, but these can fail.
#[wasm_bindgen]
extern "C" {
    type Adding;
    #[wasm_bindgen(method, catch, js_name = addTransceiver)]
    fn add_transceiver(
        this: &Adding,
        track: &MediaStreamTrack,
        init: &JsValue,
    ) -> Result<RtcRtpTransceiver, JsValue>;

    type Choosing;
    #[wasm_bindgen(method, catch, js_name = setCodecPreferences)]
    fn set_codec_preferences(this: &Choosing, codecs: &Array) -> Result<(), JsValue>;

    // Firefox throws at whoever asks a connection that is closed.
    type Describing;
    #[wasm_bindgen(method, getter, catch, js_name = localDescription)]
    fn local(this: &Describing) -> Result<Option<RtcSessionDescription>, JsValue>;
    #[wasm_bindgen(method, getter, catch, js_name = remoteDescription)]
    fn remote(this: &Describing) -> Result<Option<RtcSessionDescription>, JsValue>;
}

/// What became of an answer of the server.
#[derive(PartialEq, Eq)]
pub enum Accepted {
    /// It was to an older offer.
    Old,
    Done,
    /// Something changed in the meantime, so there has to be another offer.
    Again,
}

pub struct Peer {
    pub raw: RtcPeerConnection,
    /// Candidates that came before the description that they belong to.
    early: Vec<JsValue>,
    restarting: bool,
    offers: u32,
    again: bool,
    _candidate: Closure<dyn FnMut(RtcPeerConnectionIceEvent)>,
    _state: Closure<dyn FnMut()>,
    _track: Closure<dyn FnMut(RtcTrackEvent)>,
}

/// The relays that the page brought and those that LiveKit has itself.
pub fn configuration(page: &Array, server: &[Relay], relay_only: bool) -> RtcConfiguration {
    let relays = page.slice(0, page.length());
    for relay in signal::relays(server) {
        let urls: Array = relay.urls.iter().map(JsValue::from).collect();
        relays.push(&js::object(&[
            ("urls", urls.into()),
            ("username", relay.username.as_str().into()),
            ("credential", relay.credential.as_str().into()),
        ]));
    }
    let configuration = RtcConfiguration::new();
    configuration.set_ice_servers(&relays);
    if relay_only {
        configuration.set_ice_transport_policy(RtcIceTransportPolicy::Relay);
    }
    configuration
}

impl Peer {
    pub fn new(
        configuration: &RtcConfiguration,
        mail: &Rc<Mail>,
        build: u32,
        receiving: bool,
    ) -> Result<Self, JsValue> {
        let raw = RtcPeerConnection::new_with_configuration(configuration)?;
        let inbox = Rc::clone(mail);
        let candidate = Closure::<dyn FnMut(RtcPeerConnectionIceEvent)>::new(
            move |event: RtcPeerConnectionIceEvent| {
                let text = event
                    .candidate()
                    .and_then(|candidate| JSON::stringify(&candidate).ok()?.as_string());
                if let Some(candidate) = text {
                    inbox.push(Event::Candidate {
                        build,
                        receiving,
                        candidate,
                    });
                }
            },
        );
        let inbox = Rc::clone(mail);
        let state = Closure::<dyn FnMut()>::new(move || inbox.push(Event::Health));
        let inbox = Rc::clone(mail);
        let track = Closure::<dyn FnMut(RtcTrackEvent)>::new(move |event: RtcTrackEvent| {
            let stream = event.streams().get(0);
            inbox.push(Event::Track {
                build,
                mid: event.transceiver().mid(),
                track: event.track(),
                stream: if stream.is_undefined() {
                    String::new()
                } else {
                    js::text(&stream, "id")
                },
            });
        });
        raw.set_onicecandidate(Some(candidate.as_ref().unchecked_ref()));
        raw.set_onconnectionstatechange(Some(state.as_ref().unchecked_ref()));
        raw.set_ontrack(Some(track.as_ref().unchecked_ref()));
        Ok(Self {
            raw,
            early: Vec::new(),
            restarting: false,
            offers: 0,
            again: false,
            _candidate: candidate,
            _state: state,
            _track: track,
        })
    }

    pub fn state(&self) -> RtcPeerConnectionState {
        self.raw.connection_state()
    }

    /// The browser has closed it by itself, as after the computer has slept. Nothing brings it
    /// back.
    pub fn is_closed(&self) -> bool {
        self.state() == RtcPeerConnectionState::Closed
            || self.raw.signaling_state() == RtcSignalingState::Closed
    }

    /// The browser's newest descriptions: ours, and the server's.
    pub fn descriptions(&self) -> (Option<String>, Option<String>) {
        let raw = self.raw.unchecked_ref::<Describing>();
        let sdp = |found: Result<Option<RtcSessionDescription>, JsValue>| {
            found.ok().flatten().map(|description| description.sdp())
        };
        (sdp(raw.local()), sdp(raw.remote()))
    }

    pub fn configure(&self, configuration: &RtcConfiguration) {
        // Refused only if it changes more than the relays, and it doesn't.
        let _ = self.raw.set_configuration_with_configuration(configuration);
    }

    fn describe(kind: RtcSdpType, sdp: &str) -> RtcSessionDescriptionInit {
        let description = RtcSessionDescriptionInit::new(kind);
        description.set_sdp(sdp);
        description
    }

    async fn local(&self, kind: RtcSdpType, sdp: &str) -> Result<(), JsValue> {
        let description = Self::describe(kind, sdp);
        JsFuture::from(self.raw.set_local_description(&description)).await?;
        Ok(())
    }

    async fn remote(&mut self, kind: RtcSdpType, sdp: &str) -> Result<(), JsValue> {
        let description = Self::describe(kind, sdp);
        JsFuture::from(self.raw.set_remote_description(&description)).await?;
        self.restarting = false;
        for candidate in core::mem::take(&mut self.early) {
            self.reach(&candidate).await;
        }
        Ok(())
    }

    /// A candidate that the browser can't use leaves the others.
    async fn reach(&self, candidate: &JsValue) {
        let candidate = candidate.unchecked_ref::<RtcIceCandidateInit>();
        let added = self
            .raw
            .add_ice_candidate_with_opt_rtc_ice_candidate_init(Some(candidate));
        let _ = JsFuture::from(added).await;
    }

    pub async fn candidate(&mut self, candidate: &str) {
        let Ok(candidate) = JSON::parse(candidate) else {
            return;
        };
        if self.restarting || self.descriptions().1.is_none() {
            self.early.push(candidate);
        } else {
            self.reach(&candidate).await;
        }
    }

    /// Makes an offer, unless one is still open. Then the next one follows its
    /// answer. A restart doesn't wait, because that answer may never come.
    pub async fn offer(&mut self, restart: bool) -> Result<Option<(String, u32)>, JsValue> {
        if self.raw.signaling_state() == RtcSignalingState::HaveLocalOffer {
            if !restart {
                self.again = true;
                return Ok(None);
            }
            self.local(RtcSdpType::Rollback, "").await?;
        }
        let options = RtcOfferOptions::new();
        options.set_ice_restart(restart);
        self.restarting = restart;
        self.again = false;
        let offer = self.raw.create_offer_with_rtc_offer_options(&options);
        let sdp = js::text(&JsFuture::from(offer).await?, "sdp");
        self.local(RtcSdpType::Offer, &sdp).await?;
        self.offers += 1;
        Ok(Some((sdp, self.offers)))
    }

    pub async fn accept(
        &mut self,
        sdp: &str,
        id: u32,
        rates: &[(String, u32)],
    ) -> Result<Accepted, JsValue> {
        if id != self.offers || self.raw.signaling_state() != RtcSignalingState::HaveLocalOffer {
            return Ok(Accepted::Old);
        }
        self.remote(RtcSdpType::Answer, &sdp::limit_sound(sdp, rates))
            .await?;
        Ok(if core::mem::take(&mut self.again) {
            Accepted::Again
        } else {
            Accepted::Done
        })
    }

    pub async fn answer(&mut self, offer: &str) -> Result<String, JsValue> {
        self.remote(RtcSdpType::Offer, offer).await?;
        let answer = JsFuture::from(self.raw.create_answer()).await?;
        let sdp = sdp::keep_stereo(&js::text(&answer, "sdp"), offer);
        self.local(RtcSdpType::Answer, &sdp).await?;
        Ok(sdp)
    }

    /// Adds a track in all its sizes. The next offer has it.
    pub fn send(
        &self,
        track: &MediaStreamTrack,
        codec: VideoCodec,
        layers: &[Layer],
        in_steps: bool,
    ) -> Result<RtcRtpTransceiver, JsValue> {
        let encodings = Array::new();
        for layer in layers {
            let encoding = js::object(&[
                ("active", true.into()),
                ("maxBitrate", layer.bitrate.into()),
                ("maxFramerate", layer.rate.into()),
                ("scaleResolutionDownBy", layer.scale.into()),
            ]);
            if layers.len() > 1 {
                js::set(&encoding, "rid", &layer.rid.into());
            }
            if in_steps {
                // One size, and pictures that can be left out on the way.
                js::set(&encoding, "scalabilityMode", &"L1T3".into());
            }
            encodings.push(&encoding);
        }
        let stream = MediaStream::new()?;
        stream.add_track(track);
        let init = js::object(&[
            ("direction", "sendonly".into()),
            ("streams", Array::of1(&stream).into()),
        ]);
        if !layers.is_empty() {
            js::set(&init, "sendEncodings", &encodings);
        }
        let transceiver = self
            .raw
            .unchecked_ref::<Adding>()
            .add_transceiver(track, &init)?;
        if !layers.is_empty() {
            prefer(&transceiver, codec);
        }
        Ok(transceiver)
    }
}

/// The codecs among what a browser says that it can send or show.
fn named(known: Option<RtcRtpCapabilities>) -> Vec<VideoCodec> {
    let known = known.map(|known| known.get_codecs()).unwrap_or_default();
    let kinds: Vec<VideoCodec> = known
        .iter()
        .filter_map(|codec| signal::codec_named(&js::text(&codec, "mimeType")))
        .collect();
    let is_there = |codec: &VideoCodec| kinds.contains(codec);
    VideoCodec::USED.into_iter().filter(is_there).collect()
}

/// Some browsers are built without calls.
fn has(name: &str) -> bool {
    !js::get(&js_sys::global(), name).is_undefined()
}

pub fn shows() -> Vec<VideoCodec> {
    if !has("RTCRtpReceiver") {
        return Vec::new();
    }
    named(RtcRtpReceiver::get_capabilities("video"))
}

pub fn sends() -> Vec<VideoCodec> {
    named(RtcRtpSender::get_capabilities("video"))
}

/// Offers this codec first. [`signal::codec_place`] says why the others follow.
pub fn prefer(transceiver: &RtcRtpTransceiver, codec: VideoCodec) {
    let Some(known) = RtcRtpSender::get_capabilities("video") else {
        return;
    };
    let known = known.get_codecs();
    let codecs = Array::new();
    for place in 0..3 {
        for one in known.iter() {
            if signal::codec_place(&js::text(&one, "mimeType"), codec) == Some(place) {
                codecs.push(&one);
            }
        }
    }
    // A browser without this keeps its order, and the server chooses.
    let _ = transceiver
        .unchecked_ref::<Choosing>()
        .set_codec_preferences(&codecs);
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.raw.set_onicecandidate(None);
        self.raw.set_onconnectionstatechange(None);
        self.raw.set_ontrack(None);
        self.raw.close();
    }
}
