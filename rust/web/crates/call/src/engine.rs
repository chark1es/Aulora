//! Does what the plan and the room say, one event after the other.
use crate::{
    call::{Mine, Page, Status, Track},
    hearing::Hearing,
    js, layers,
    mail::{Event, Mail},
    peer::{Accepted, Peer, configuration, sends},
    plan::{Do, Health, Over, Plan},
    room::{News, Room, Step},
    sdp,
    sending::{Capture, Sending, Stage},
    sight::{Eye, Sight},
    signal::{self, Join, Known, Relay, Response, Source},
    socket::Socket,
};
use aulora_api::calls::VideoCodec;
use core::cell::RefCell;
use js_sys::Array;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    HtmlAudioElement, MediaStream, MediaStreamTrack, Response as Reply, RtcPeerConnection,
    RtcPeerConnectionState as Is,
};

const TICK: i32 = 500;

#[wasm_bindgen]
extern "C" {
    /// An audio element. Not every browser lets a page choose the speaker.
    type Speakers;
    #[wasm_bindgen(method, catch, js_name = setSinkId)]
    fn set_sink(this: &Speakers, id: &str) -> Result<js_sys::Promise, JsValue>;
}

/// A track that arrives.
struct Playing {
    sid: String,
    who: String,
    source: Source,
    /// Sound is played here. Pictures belong to the page.
    sound: Option<HtmlAudioElement>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        if let Some(sound) = &self.sound {
            sound.set_src_object(None);
        }
    }
}

/// Ticks, and hears when the network comes back.
struct Clock {
    handle: i32,
    _tick: Closure<dyn FnMut()>,
    look: Closure<dyn FnMut()>,
}

impl Clock {
    fn start(mail: &Rc<Mail>) -> Option<Self> {
        let window = web_sys::window()?;
        let inbox = Rc::clone(mail);
        let tick = Closure::<dyn FnMut()>::new(move || inbox.push(Event::Tick));
        let inbox = Rc::clone(mail);
        let look = Closure::<dyn FnMut()>::new(move || inbox.push(Event::Look));
        let handle = window
            .set_interval_with_callback_and_timeout_and_arguments_0(
                tick.as_ref().unchecked_ref(),
                TICK,
            )
            .ok()?;
        let _ = window.add_event_listener_with_callback("online", look.as_ref().unchecked_ref());
        Some(Self {
            handle,
            _tick: tick,
            look,
        })
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            window.clear_interval_with_handle(self.handle);
            let look = self.look.as_ref().unchecked_ref();
            let _ = window.remove_event_listener_with_callback("online", look);
        }
    }
}

pub struct Engine {
    mail: Rc<Mail>,
    page: Rc<dyn Page>,
    relay_only: bool,
    /// The connections of now, for whoever measures them.
    open: Rc<RefCell<Vec<RtcPeerConnection>>>,
    plan: Plan,
    room: Room,
    url: String,
    token: String,
    relays: Array,
    socket: Option<Socket>,
    turn: u32,
    /// Counts the devices that were opened again.
    tickets: u32,
    ticks: u32,
    attempt: u32,
    /// The server hasn't said yet whether we are in.
    fresh: bool,
    build: u32,
    sender: Option<Peer>,
    receiver: Option<Peer>,
    /// Which track each part of the newest offer carries.
    parts: Vec<(String, String)>,
    sending: Vec<Sending>,
    muted: Vec<Source>,
    /// What everyone in the call can show.
    codecs: Vec<VideoCodec>,
    playing: Vec<Playing>,
    hearing: Hearing,
    volumes: Vec<(String, f64)>,
    deaf: bool,
    speaker: String,
    /// Of everybody.
    loudness: f64,
    /// Our camera leaves out its largest picture.
    lowered: bool,
    browser: (&'static str, &'static str),
    /// The track of our microphone that the others can hear, as the page was told.
    voiced: Option<String>,
}

fn nothing() -> Vec<Do> {
    Vec::new()
}

/// Asks the browser to play a track, and waits for nothing. Some browsers never
/// answer without a sound output.
fn start(playing: &Playing, mail: &Rc<Mail>, hearing: &mut Hearing) {
    let Some(Ok(started)) = playing.sound.as_ref().map(|sound| sound.play()) else {
        return;
    };
    hearing.asked(&playing.sid, js::now());
    let (mail, sid) = (Rc::clone(mail), playing.sid.clone());
    spawn_local(async move {
        let refused = match JsFuture::from(started).await {
            Ok(_) => false,
            Err(error) if js::text(&error, "name") == "NotAllowedError" => true,
            // It was replaced before it began, and is asked for again.
            Err(_) => return,
        };
        mail.push(Event::Started { sid, refused });
    });
}

impl Engine {
    pub fn new(
        mail: Rc<Mail>,
        page: Rc<dyn Page>,
        relay_only: bool,
        open: Rc<RefCell<Vec<RtcPeerConnection>>>,
    ) -> Self {
        Self {
            mail,
            page,
            relay_only,
            open,
            plan: Plan::new((js_sys::Math::random() * f64::from(u32::MAX)) as u32),
            room: Room::default(),
            url: String::new(),
            token: String::new(),
            relays: Array::new(),
            socket: None,
            turn: 0,
            tickets: 0,
            ticks: 0,
            attempt: 0,
            fresh: false,
            build: 0,
            sender: None,
            receiver: None,
            parts: Vec::new(),
            sending: Vec::new(),
            muted: Vec::new(),
            codecs: vec![VideoCodec::Vp8],
            playing: Vec::new(),
            hearing: Hearing::default(),
            volumes: Vec::new(),
            deaf: false,
            speaker: String::new(),
            loudness: 1.0,
            lowered: false,
            browser: js::browser(),
            voiced: None,
        }
    }

    pub async fn run(mut self) {
        let clock = Clock::start(&self.mail);
        loop {
            // After everything that can end or begin it, and before anything is waited for.
            self.follow_voice();
            let event = self.mail.next().await;
            let mut todo = self.take(event).await;
            todo.extend(self.plan.media(js::now(), self.health()));
            if let Some(over) = self.act(todo) {
                // Nothing may be on any more when the page hears of the end.
                self.mail.close();
                self.sending.clear();
                self.follow_voice();
                self.silence();
                self.hangup();
                self.disconnect();
                drop(clock);
                self.page.status(Status::Over(over));
                return;
            }
        }
    }

    fn act(&mut self, todo: Vec<Do>) -> Option<Over> {
        for next in todo {
            match next {
                Do::AskGrant => self.page.grant(),
                Do::Open { resume } => self.connect(resume),
                Do::Hangup => self.hangup(),
                Do::Ping => self.post(&signal::ping(js_sys::Date::now() as u64)),
                Do::Tell(state) => self.page.status(Status::Now(state)),
                Do::End(over) => return Some(over),
            }
        }
        None
    }

    async fn take(&mut self, event: Event) -> Vec<Do> {
        let now = js::now();
        match event {
            Event::Join => return self.plan.start(now),
            Event::Grant { url, token, relays } => {
                (self.url, self.token, self.relays) = (url, token, relays);
                return self.plan.granted(now);
            }
            Event::Refuse => return self.plan.refused(),
            Event::Denied { attempt } if attempt == self.attempt && !self.plan.is_live() => {
                return self.plan.refused();
            }
            Event::Leave => {
                self.post(&signal::leave());
                return self.plan.left();
            }
            Event::Message { turn, bytes } if turn == self.turn => {
                self.plan.heard(now);
                // What a newer server says in a new way is skipped.
                if let Some(response) = signal::read(&bytes) {
                    return self.hear(response).await;
                }
            }
            Event::Closed { turn } if turn == self.turn => {
                if self.fresh {
                    self.ask_why();
                }
                return self.plan.closed(now);
            }
            Event::Candidate {
                build,
                receiving,
                candidate,
            } if build == self.build => {
                self.post(&signal::trickle(&candidate, receiving));
            }
            Event::Track {
                build,
                mid,
                track,
                stream,
            } if build == self.build => {
                self.play(mid.as_deref(), &track, &stream);
            }
            Event::Allow(identities) => {
                let step = self.room.allow(identities);
                self.carry(step);
            }
            Event::Codecs(codecs) => {
                self.codecs = codecs;
                self.follow_codecs().await;
            }
            Event::Show { who, source, size } => {
                let step = self.room.show(&who, source, size);
                self.carry(step);
            }
            Event::Hide { who, source } => {
                let step = self.room.hide(&who, source);
                self.carry(step);
            }
            Event::Send(capture) => {
                self.send(capture).await;
                // The next share goes out on the track of the one before. Somebody can have come in
                // between who can't show its codec.
                self.follow_codecs().await;
            }
            Event::Again { ticket, capture } => self.opened(ticket, capture).await,
            Event::Mute { source, muted } => self.mute(source, muted),
            Event::Stop(source) => self.stop(source, Mine::Off).await,
            Event::Ended { source, id } => {
                if self.sending.iter().any(|sending| sending.is_track(&id)) {
                    self.stop(source, Mine::Lost).await;
                }
            }
            Event::Reshaped => self.report(Source::Microphone, Mine::Off),
            Event::Volume { who, volume } => {
                self.volumes.retain(|(other, _)| *other != who);
                self.volumes.push((who, volume));
                self.set_sound();
            }
            Event::Deafen(deaf) => {
                self.deaf = deaf;
                self.set_sound();
            }
            Event::Loudness(loudness) => {
                self.loudness = loudness.clamp(0.0, 1.0);
                self.set_sound();
            }
            // Also back to the system's own, which has no name.
            Event::Speaker(id) => {
                self.speaker = id;
                for playing in &self.playing {
                    self.set_speaker(playing);
                }
            }
            Event::Lower(lowered) => {
                self.lowered = lowered;
                let camera = |sending: &&mut Sending| sending.source == Source::Camera;
                if let Some(sending) = self.sending.iter_mut().find(camera) {
                    sending.lower(lowered, self.browser.0 == "firefox").await;
                }
            }
            Event::Filter(filter) => {
                let voice = |sending: &&Sending| sending.source == Source::Microphone;
                if let Some(sending) = self.sending.iter().find(voice) {
                    sending.shape(filter);
                }
            }
            Event::Listen => {
                for playing in &self.playing {
                    start(playing, &self.mail, &mut self.hearing);
                }
            }
            Event::Started { sid, refused } => {
                if refused {
                    self.hearing.refused(&sid);
                } else {
                    self.hearing.plays(&sid);
                }
                self.tell_sound();
            }
            Event::Tick => {
                self.tell_sound();
                self.ticks = self.ticks.wrapping_add(1);
                if self.ticks.is_multiple_of(2) {
                    self.look_at_camera(now).await;
                }
                return self.plan.tick(now);
            }
            Event::Look => return self.plan.look(now),
            // Of a connection that is gone, or only to look at the health.
            _ => {}
        }
        nothing()
    }

    fn post(&self, bytes: &[u8]) {
        if let Some(socket) = &self.socket {
            socket.send(bytes);
        }
    }

    fn hangup(&mut self) {
        self.socket = None;
        self.turn += 1;
    }

    fn silence(&mut self) {
        for playing in core::mem::take(&mut self.playing) {
            if playing.sound.is_none() {
                self.page.picture(&playing.who, playing.source, None);
            }
        }
    }

    fn disconnect(&mut self) {
        self.sender = None;
        self.receiver = None;
        self.open.borrow_mut().clear();
    }

    fn connect(&mut self, resume: bool) {
        // A track that the server may or may not know of can't be sorted out, and what the
        // browser has closed can't go on.
        let resume = resume
            && !self.has_closed()
            && !self
                .sending
                .iter()
                .any(|sending| sending.stage == Stage::Asked);
        if !resume {
            self.silence();
            self.disconnect();
            self.sending
                .retain(|sending| sending.is_on() || sending.awaits.is_some());
            for sending in &mut self.sending {
                sending.reset();
            }
        }
        self.hangup();
        self.attempt += 1;
        self.fresh = true;
        let mut url = self.path("/rtc");
        // The server has a few exceptions for its JavaScript client in some
        // browsers. They are about the browsers, so they are for us too.
        url.push_str("&auto_subscribe=0&sdk=js&version=2.23.0&protocol=15&browser=");
        url.push_str(self.browser.0);
        url.push_str("&os=");
        url.push_str(self.browser.1);
        if resume {
            url.push_str("&reconnect=1&reconnect_reason=1&sid=");
            url.push_str(self.room.my_sid());
        }
        self.socket = Socket::open(&url, &self.mail, self.turn);
        if self.socket.is_none() {
            self.mail.push(Event::Closed { turn: self.turn });
        }
    }

    fn path(&self, path: &str) -> String {
        let mut url = self.url.trim_end_matches('/').to_owned();
        url.push_str(path);
        url.push_str("?access_token=");
        url.push_str(&self.token);
        url
    }

    /// A browser doesn't tell a page why a socket didn't open. A request does.
    fn ask_why(&self) {
        let (mail, attempt) = (Rc::clone(&self.mail), self.attempt);
        // From ws and wss to http and https.
        let url = self.path("/rtc/validate").replacen("ws", "http", 1);
        spawn_local(async move {
            let Some(window) = web_sys::window() else {
                return;
            };
            if let Ok(reply) = JsFuture::from(window.fetch_with_str(&url)).await {
                let status = reply.unchecked_into::<Reply>().status();
                if status == 401 || status == 403 {
                    mail.push(Event::Denied { attempt });
                }
            }
        });
    }

    async fn hear(&mut self, response: Response) -> Vec<Do> {
        let now = js::now();
        if self.fresh {
            // Anything else before this is about a connection that is over.
            return match response {
                Response::Join(join) => self.joined(join),
                Response::Resumed(relays) => self.resumed(&relays).await,
                Response::Leave(leave) => self.plan.leave(now, leave),
                _ => nothing(),
            };
        }
        match response {
            Response::Offer(offer) => {
                self.parts = offer.tracks;
                let Some(receiver) = &mut self.receiver else {
                    return nothing();
                };
                match receiver.answer(&offer.sdp).await {
                    Ok(answer) => self.post(&signal::answer(&answer, offer.id)),
                    Err(_) => return self.plan.broken(js::now()),
                }
            }
            Response::Answer(answer) => return self.accept(&answer.sdp, answer.id).await,
            Response::Trickle {
                candidate,
                receiving,
            } => {
                let peer = if receiving {
                    &mut self.receiver
                } else {
                    &mut self.sender
                };
                if let Some(peer) = peer {
                    peer.candidate(&candidate).await;
                }
            }
            Response::Update(members) => {
                let step = self.room.update(members);
                self.carry(step);
            }
            Response::Published {
                cid,
                sid,
                codec,
                info,
            } => {
                let muted = &self.muted;
                let Some(sending) = self
                    .sending
                    .iter_mut()
                    .find(|sending| sending.cid == cid && sending.stage == Stage::Asked)
                else {
                    return nothing();
                };
                sending.stage = Stage::Offered;
                (sending.sid, sending.info) = (sid, info);
                let quiet = !sending.is_on() || muted.contains(&sending.source);
                let state = signal::mute(&sending.sid, quiet);
                if let Some(codec) = codec {
                    sending.settle(codec);
                }
                sending.keep_size().await;
                self.post(&state);
                return self.offer(false).await;
            }
            Response::Refused { cid } => {
                let refused =
                    |sending: &Sending| sending.stage == Stage::Asked && sending.cid == cid;
                self.withdraw(refused).await;
            }
            Response::Unpublished { sid } => {
                self.withdraw(|sending| sending.sid == sid).await;
            }
            // Only we ourselves can turn a microphone on again.
            Response::Mute { sid, muted: true } => {
                let source = self
                    .sending
                    .iter()
                    .find(|sending| sending.sid == sid)
                    .map(|sending| sending.source);
                match source {
                    Some(Source::Microphone) => {
                        self.mute(Source::Microphone, true);
                        self.page.mine(Source::Microphone, Mine::Silenced);
                    }
                    // Nobody has a button to unmute a picture, so it is off.
                    Some(source) => self.stop(source, Mine::Refused).await,
                    None => {}
                }
            }
            Response::Wanted { sid, sizes } => {
                if let Some(sending) = self.sending.iter_mut().find(|s| s.sid == sid) {
                    sending.choose(sizes, self.browser.0 == "firefox").await;
                }
            }
            Response::Speakers(speakers) => {
                let news = self.room.speakers(speakers);
                self.tell(news);
            }
            Response::Connections(list) => self.tell(self.room.connections(list)),
            Response::Leave(leave) => return self.plan.leave(now, leave),
            _ => {}
        }
        nothing()
    }

    fn joined(&mut self, join: Join) -> Vec<Do> {
        self.fresh = false;
        self.silence();
        self.disconnect();
        self.build += 1;
        let configuration = configuration(&self.relays, &join.relays, self.relay_only);
        let peer = |receiving| Peer::new(&configuration, &self.mail, self.build, receiving);
        let (Ok(sender), Ok(receiver)) = (peer(false), peer(true)) else {
            return self.plan.broken(js::now());
        };
        self.open
            .borrow_mut()
            .extend([sender.raw.clone(), receiver.raw.clone()]);
        (self.sender, self.receiver) = (Some(sender), Some(receiver));
        self.plan.signalled(js::now(), join.silence, join.interval);
        let step = self.room.join(join);
        self.carry(step);
        self.publish();
        nothing()
    }

    fn has_closed(&self) -> bool {
        let mut peers = self.sender.iter().chain(&self.receiver);
        peers.any(Peer::is_closed)
    }

    async fn resumed(&mut self, relays: &[Relay]) -> Vec<Do> {
        self.fresh = false;
        if self.has_closed() {
            // Just now. The next try begins with new ones.
            self.hangup();
            return self.plan.closed(js::now());
        }
        let configuration = configuration(&self.relays, relays, self.relay_only);
        for peer in self.sender.iter().chain(&self.receiver) {
            peer.configure(&configuration);
        }
        let (answer, offer) = self
            .receiver
            .as_ref()
            .map(Peer::descriptions)
            .unwrap_or_default();
        let published: Vec<(&str, &[u8])> = self
            .sending
            .iter()
            .filter(|sending| sending.is_known())
            .map(|sending| (sending.cid.as_str(), sending.info.as_slice()))
            .collect();
        self.post(&signal::sync(&Known {
            answer: answer.as_deref(),
            offer: offer.as_deref(),
            subscribed: &self.room.subscribed(),
            published: &published,
        }));
        self.plan.signalled(js::now(), 0, 0);
        let step = self.room.resume();
        self.carry(step);
        // What was said just before the loss may never have arrived.
        for sending in self.sending.iter().filter(|sending| sending.is_known()) {
            self.post(&signal::mute(&sending.sid, self.is_quiet(sending)));
        }
        if self
            .sending
            .iter()
            .any(|sending| sending.stage != Stage::Waiting)
        {
            return self.offer(true).await;
        }
        self.publish();
        nothing()
    }

    async fn offer(&mut self, restart: bool) -> Vec<Do> {
        let Some(sender) = &mut self.sender else {
            return nothing();
        };
        match sender.offer(restart).await {
            Ok(Some((offer, id))) => self.post(&signal::offer(&offer, id)),
            Ok(None) => {}
            Err(_) => return self.plan.broken(js::now()),
        }
        nothing()
    }

    async fn accept(&mut self, answer: &str, id: u32) -> Vec<Do> {
        let rates: Vec<_> = self.sending.iter().filter_map(Sending::rate).collect();
        let Some(sender) = &mut self.sender else {
            return nothing();
        };
        match sender.accept(answer, id, &rates).await {
            Ok(Accepted::Old) => {}
            Ok(Accepted::Again) => return self.offer(false).await,
            Ok(Accepted::Done) => {
                for sending in &mut self.sending {
                    if sending.stage == Stage::Offered {
                        sending.stage = Stage::Live;
                    }
                }
                self.follow_codecs().await;
                self.publish();
            }
            Err(_) => return self.plan.broken(js::now()),
        }
        nothing()
    }

    /// Asks for one track after the other, because the server guesses which is
    /// which when a browser names a track in its own way.
    fn publish(&mut self) {
        let busy = |sending: &Sending| matches!(sending.stage, Stage::Asked | Stage::Offered);
        // Without the server's ear the question would be lost.
        let hears = self.socket.is_some() && !self.fresh;
        if !hears || self.sending.iter().any(busy) {
            return;
        }
        let Some(sender) = &self.sender else {
            return;
        };
        let waiting = |sending: &&mut Sending| sending.stage == Stage::Waiting && sending.is_on();
        let Some(sending) = self.sending.iter_mut().find(waiting) else {
            return;
        };
        let source = sending.source;
        let quiet = self.muted.contains(&source);
        let share = layers::codec(&self.codecs, &sends(), js::is_chromium());
        // A browser can name a codec and still refuse it for a share.
        let begun = sending
            .begin(sender, quiet, share)
            .or_else(|_| sending.begin(sender, quiet, VideoCodec::Vp8));
        if let Ok(request) = begun {
            self.post(&request);
        } else {
            self.sending.retain(|sending| sending.source != source);
            self.refuse(source);
        }
    }

    /// Says that a device is off because the server or the browser doesn't take it.
    fn refuse(&self, source: Source) {
        if source.is_video() {
            self.page.own(source, None);
        }
        self.page.mine(source, Mine::Refused);
    }

    /// Moves a running share to VP8 when somebody comes who can't show what it is sent
    /// in. It stays there, because each move stops the picture for a moment.
    async fn follow_codecs(&mut self) {
        let hears = self.socket.is_some() && !self.fresh;
        let is_unseen = |sending: &Sending| {
            sending.source == Source::Share
                && sending.stage == Stage::Live
                && sending.is_on()
                && sending.codec != VideoCodec::Vp8
                && !self.codecs.contains(&sending.codec)
        };
        let Some(at) = self.sending.iter().position(is_unseen).filter(|_| hears) else {
            return;
        };
        let old = self.sending.remove(at);
        // The next offer says that it is gone.
        self.post(&signal::mute(&old.sid, true));
        match old.again().await {
            Some(capture) => self.send(capture).await,
            None => self.refuse(Source::Share),
        }
    }

    /// Gives the page our voice for exactly as long as it really goes into the call: the server
    /// has taken the track, and what sends it is connected. Being connected otherwise isn't
    /// enough, and neither is an open microphone. Whether it is muted, the page knows.
    fn follow_voice(&mut self) {
        let goes_out = self
            .sender
            .as_ref()
            .is_some_and(|sender| sender.state() == Is::Connected);
        let microphone = self.sending.iter().find(|sending| {
            goes_out && sending.source == Source::Microphone && sending.stage == Stage::Live
        });
        let stream = microphone.and_then(Sending::stream);
        let track = microphone.and_then(Sending::track);
        if track != self.voiced {
            self.voiced = track;
            self.page.voice(stream.as_ref());
        }
    }

    fn is_quiet(&self, sending: &Sending) -> bool {
        !sending.is_on() || self.muted.contains(&sending.source)
    }

    /// Tells the server and the page whether something of ours is to be had.
    fn report(&self, source: Source, off: Mine) {
        let Some(sending) = self.sending.iter().find(|sending| sending.source == source) else {
            return;
        };
        let quiet = self.is_quiet(sending);
        sending.enable(!quiet);
        if sending.is_known() {
            self.post(&signal::mute(&sending.sid, quiet));
        }
        if source.is_video() {
            self.page.own(source, sending.stream().as_ref());
        } else if source == Source::Microphone && sending.is_on() {
            self.page.shaped(sending.is_shaped());
        }
        self.page.mine(
            source,
            match (sending.is_on(), quiet) {
                (false, _) => off,
                (true, true) => Mine::Muted,
                (true, false) => Mine::On,
            },
        );
    }

    async fn send(&mut self, capture: Capture) {
        let source = capture.source;
        // Before anything can leave: a new microphone is as quiet as the last.
        capture.enable(!self.muted.contains(&source));
        let size = (capture.width, capture.height);
        let known = self
            .sending
            .iter_mut()
            .find(|sending| sending.source == source);
        if let Some(sending) = known {
            if sending.replace(capture, &self.mail).await.is_err() {
                // The one before isn't what its owner chose any more, so it goes too.
                self.stop(source, Mine::Refused).await;
                return;
            }
            if source.is_video() && sending.is_known() {
                let resize = signal::resize(&sending.sid, size.0, size.1);
                self.post(&resize);
            }
        } else {
            let mut sending = Sending::new(capture, &self.mail);
            sending.lowered = self.lowered && source == Source::Camera;
            self.sending.push(sending);
        }
        self.report(source, Mine::Off);
        self.publish();
    }

    /// A camera can be on and give no pictures. Then it is opened once again, and
    /// if that doesn't help, its owner is told.
    async fn look_at_camera(&mut self, now: f64) {
        // A page that nobody sees may get no pictures from its camera, as on a phone.
        let quiet = self.muted.contains(&Source::Camera) || !self.plan.is_live() || js::is_hidden();
        let camera = |sending: &&mut Sending| sending.source == Source::Camera;
        let Some(sending) = self.sending.iter_mut().find(camera) else {
            return;
        };
        let pictures = if quiet || !sending.is_watched() {
            None
        } else {
            sending.pictures().await
        };
        let Some(pictures) = pictures else {
            sending.eye.rest();
            return;
        };
        let state = match sending.eye.look(pictures, now) {
            None => return,
            Some(Sight::Back) => Mine::On,
            Some(Sight::Blind) => Mine::Still,
            Some(Sight::Again) => {
                if let Some((camera, width, height, rate)) = sending.close().await {
                    self.page.own(Source::Camera, None);
                    self.tickets += 1;
                    let ticket = self.tickets;
                    sending.awaits = Some(ticket);
                    let mail = Rc::clone(&self.mail);
                    spawn_local(async move {
                        // With the same background, or not at all.
                        let filmed = camera.film().await.ok();
                        let capture = filmed.map(|filmed| Capture {
                            source: Source::Camera,
                            track: filmed.track,
                            width,
                            height,
                            rate,
                            ours: true,
                            again: Some(camera),
                            shaper: filmed.shaper,
                        });
                        mail.push(Event::Again { ticket, capture });
                    });
                    return;
                }
                sending.eye.give_up();
                Mine::Still
            }
        };
        self.page.mine(Source::Camera, state);
    }

    /// In the meantime somebody can have turned the camera off, or chosen another.
    async fn opened(&mut self, ticket: u32, capture: Option<Capture>) {
        let awaits = |sending: &Sending| sending.awaits == Some(ticket);
        let is_awaited = self.sending.iter().any(awaits);
        match capture {
            Some(capture) if is_awaited => {
                self.send(capture).await;
                let camera = |sending: &&mut Sending| sending.source == Source::Camera;
                if let Some(sending) = self.sending.iter_mut().find(camera) {
                    sending.eye = Eye::opened_again(js::now());
                }
            }
            Some(capture) => capture.stop(),
            None if is_awaited => self.stop(Source::Camera, Mine::Lost).await,
            None => {}
        }
    }

    fn mute(&mut self, source: Source, muted: bool) {
        self.muted.retain(|other| *other != source);
        if muted {
            self.muted.push(source);
        }
        self.report(source, Mine::Off);
    }

    async fn stop(&mut self, source: Source, why: Mine) {
        let Some(sending) = self
            .sending
            .iter_mut()
            .find(|sending| sending.source == source)
        else {
            return;
        };
        sending.stop().await;
        self.report(source, why);
        self.sending.retain(|sending| {
            sending.is_on() || sending.awaits.is_some() || sending.stage != Stage::Waiting
        });
    }

    async fn withdraw(&mut self, is_over: impl Fn(&Sending) -> bool) {
        if let Some(at) = self.sending.iter().position(is_over) {
            let sending = self.sending.remove(at);
            let source = sending.source;
            sending.withdraw().await;
            self.refuse(source);
            self.publish();
        }
    }

    fn carry(&mut self, step: Step) {
        for message in &step.send {
            self.post(message);
        }
        self.tell(step.news);
        let room = &self.room;
        let (keep, over) = core::mem::take(&mut self.playing)
            .into_iter()
            .partition(|playing: &Playing| room.owner(&playing.sid).is_some());
        self.playing = keep;
        for old in over {
            // A share that moved to another codec is here already.
            let same = |new: &Playing| new.who == old.who && new.source == old.source;
            if old.sound.is_none() && !self.playing.iter().any(same) {
                self.page.picture(&old.who, old.source, None);
            }
        }
    }

    fn tell(&self, news: Vec<News>) {
        for next in news {
            let page = &self.page;
            match next {
                News::Here { who } => page.person(&who, true),
                News::Gone { who } => page.person(&who, false),
                News::On { who, source } => page.track(&who, source, Track::On),
                News::Muted { who, source } => page.track(&who, source, Track::Muted),
                News::Off { who, source } => page.track(&who, source, Track::Off),
                News::Speaking { who, level } => page.speaking(&who, level),
                News::Connection { who, quality } => page.connection(&who, quality),
            }
        }
    }

    fn play(&mut self, mid: Option<&str>, track: &MediaStreamTrack, stream: &str) {
        let part = self
            .parts
            .iter()
            .find(|(part, _)| Some(part.as_str()) == mid);
        let id = track.id();
        let named = part.map(|(_, sid)| sid.as_str());
        let Some(sid) = sdp::track(named, &id, stream).map(str::to_owned) else {
            return;
        };
        let Some((who, source)) = self.room.owner(&sid) else {
            return;
        };
        let who = who.to_owned();
        let Ok(stream) = MediaStream::new() else {
            return;
        };
        stream.add_track(track);
        let sound = if source.is_video() {
            self.page.picture(&who, source, Some(&stream));
            None
        } else {
            let Ok(sound) = HtmlAudioElement::new() else {
                return;
            };
            sound.set_autoplay(true);
            sound.set_src_object(Some(&stream));
            Some(sound)
        };
        self.playing.retain(|playing| playing.sid != sid);
        let playing = Playing {
            sid,
            who,
            source,
            sound,
        };
        if !self.speaker.is_empty() {
            self.set_speaker(&playing);
        }
        start(&playing, &self.mail, &mut self.hearing);
        self.playing.push(playing);
        self.set_sound();
    }

    fn tell_sound(&mut self) {
        let playing = &self.playing;
        self.hearing
            .keep(|sid| playing.iter().any(|playing| playing.sid == sid));
        if let Some(sound) = self.hearing.news(js::now()) {
            self.page.sound(sound);
        }
    }

    fn set_sound(&self) {
        for playing in &self.playing {
            if let Some(sound) = &playing.sound {
                let chosen = self.volumes.iter().find(|(who, _)| *who == playing.who);
                let own = chosen.map_or(1.0, |(_, volume)| volume.clamp(0.0, 1.0));
                sound.set_volume(own * self.loudness);
                sound.set_muted(self.deaf);
            }
        }
    }

    fn set_speaker(&self, playing: &Playing) {
        if let Some(sound) = &playing.sound
            && let Ok(chosen) = sound.unchecked_ref::<Speakers>().set_sink(&self.speaker)
        {
            // If the speaker is gone, the sound stays where it was.
            spawn_local(async move {
                let _ = JsFuture::from(chosen).await;
            });
        }
    }

    fn health(&self) -> Health {
        let sends = self
            .sending
            .iter()
            .any(|sending| sending.stage == Stage::Live);
        let states: Vec<Is> = self
            .receiver
            .iter()
            .chain(self.sender.iter().filter(|_| sends))
            .map(Peer::state)
            .collect();
        if states
            .iter()
            .any(|state| matches!(state, Is::Failed | Is::Closed))
        {
            Health::Failed
        } else if states.contains(&Is::Disconnected) {
            Health::Interrupted
        } else if states.first() == Some(&Is::Connected) {
            Health::Up
        } else {
            Health::Pending
        }
    }
}
