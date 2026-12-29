//! The person's own voice on its way into a transcript, as far as a browser is needed
//! for it: reading the microphone and one socket to the transcriber. When and what is
//! sent is decided by `aulora_client_calls::scribe`.
use crate::{filter::beside, js};
use aulora_api::{Id, transcripts::SOCKET};
use aulora_client_calls::scribe::{
    Act, END, FRAME_BYTES, Refusal, Scribe, Scribing, WAITING, hello,
};
use core::cell::{Cell, RefCell};
use js_sys::{Array, Uint8Array};
use std::rc::{Rc, Weak};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AudioContext, AudioContextState, AudioWorkletNode, CloseEvent, Document, DomRect, Element,
    MediaStream, MediaStreamAudioSourceNode, MediaStreamTrack, MessageEvent, MessagePort,
    WebSocket,
};

/// The code of a connection that was lost.
const LOST: u16 = 1006;
/// How many seconds a browser may take to begin reading a microphone.
const PATIENCE: u32 = 10;

/// What the page does for a voice. It may answer at once or later.
pub trait Clerk {
    /// Ask the server, and give the answer to [`Writer::ticket`].
    fn ticket(&self, line: u32, transcript: Id);
    /// Tell the server until it has heard it, and then [`Writer::told`].
    fn tell(&self, transcript: Id, out: bool);
    /// [`Writer::state`] gives something else now.
    fn changed(&self);
}

/// What a page sees of it. A test can fill it too.
pub trait Writer {
    /// Everything that it needs to know of the call. Call it with every change: the
    /// transcript that the call names, and whether the call hears this person.
    fn look(&self, transcript: Option<&Id>, heard: bool);
    /// The microphone as it is sent, or that there is none now.
    fn microphone(&self, stream: Option<&MediaStream>);
    /// Whether the person can see the notice now: [`notice_is_seen`]. Say it about once a
    /// second, and at once when the page goes out of sight.
    fn sees(&self, seen: bool);
    /// About once a second.
    fn tick(&self);
    fn ticket(&self, line: u32, answer: Result<String, Refusal>);
    fn told(&self, transcript: &Id, done: bool);
    /// The server says how they have decided.
    fn decided(&self, out: bool);
    fn keep_out(&self, out: bool);
    fn again(&self);
    fn state(&self) -> Scribing;
}

fn now() -> u64 {
    js::now() as u64
}

/// Reads the microphone, beside the call that sends it.
struct Tap {
    context: AudioContext,
    port: MessagePort,
    /// How often in a row it was found not to have begun. `None` once it has.
    waits: Cell<Option<u32>>,
    /// A browser may throw away what nobody holds.
    _nodes: (MediaStreamAudioSourceNode, AudioWorkletNode),
    _frames: Closure<dyn FnMut(MessageEvent)>,
}

impl Tap {
    async fn open(
        stream: &MediaStream,
        frames: Closure<dyn FnMut(MessageEvent)>,
    ) -> Result<Self, JsValue> {
        let context = AudioContext::new()?;
        match Self::connect(&context, stream).await {
            Ok((port, nodes)) => {
                port.set_onmessage(Some(frames.as_ref().unchecked_ref()));
                Ok(Self {
                    context,
                    port,
                    waits: Cell::new(Some(0)),
                    _nodes: nodes,
                    _frames: frames,
                })
            }
            Err(error) => {
                let _ = context.close();
                Err(error)
            }
        }
    }

    async fn connect(
        context: &AudioContext,
        stream: &MediaStream,
    ) -> Result<(MessagePort, (MediaStreamAudioSourceNode, AudioWorkletNode)), JsValue> {
        beside(context).await?;
        // Without a sound output some browsers never answer, so nothing waits for it.
        let _ = context.resume();
        let source = context.create_media_stream_source(stream)?;
        let node = AudioWorkletNode::new(context, "voice")?;
        // Nobody hears it. Only what leads to the end is run at all.
        let silence = context.create_gain()?;
        silence.gain().set_value(0.0);
        source.connect_with_audio_node(&node)?;
        node.connect_with_audio_node(&silence)?;
        silence.connect_with_audio_node(&context.destination())?;
        Ok((node.port()?, (source, node)))
    }

    fn listen(&self, on: bool) {
        let _ = self.port.post_message(&JsValue::from_bool(on));
    }

    /// Call it once a second. True if the browser never begins to read, as Firefox does on a
    /// computer without a sound output. It says nothing about that itself.
    fn is_dead(&self) -> bool {
        if self.context.state() == AudioContextState::Running {
            self.waits.set(None);
            return false;
        }
        // Also after a phone call or another program has stopped it.
        let _ = self.context.resume();
        let waits = self.waits.get().map(|waits| waits + 1);
        self.waits.set(waits);
        waits.is_some_and(|waits| waits > PATIENCE)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        self.port.set_onmessage(None);
        self.listen(false);
        let _ = self.context.close();
    }
}

/// The page names these files, because their names say what is in them.
#[must_use]
pub fn named(what: &str) -> Option<String> {
    let document = web_sys::window()?.document()?;
    let named = document
        .query_selector(&format!("meta[name={what}]"))
        .ok()??;
    named.get_attribute("content")
}

/// Whether everything that says that the call is being transcribed can be read now: it is drawn,
/// all of it is on the screen and nothing covers it, in a page that is in front. Whatever says it
/// has the attribute `data-transcribed`.
#[must_use]
pub fn notice_is_seen() -> bool {
    let document = web_sys::window().and_then(|window| window.document());
    let Some(document) = document.filter(|document| !document.hidden()) else {
        return false;
    };
    let Ok(all) = document.query_selector_all("[data-transcribed]") else {
        return false;
    };
    let all = (0..all.length()).filter_map(|at| all.get(at));
    let mut drawn = all
        .map(JsCast::unchecked_into::<Element>)
        .map(|element| (element.get_bounding_client_rect(), element))
        .filter(|(area, _)| area.width() > 0.0 && area.height() > 0.0)
        .peekable();
    drawn.peek().is_some() && drawn.all(|(area, element)| is_in_sight(&document, &area, &element))
}

/// Asks the browser what stands in the middle and at each side of it. That is something else if it
/// is scrolled away, cut off or behind anything, and nothing at all outside of the window.
fn is_in_sight(document: &Document, area: &DomRect, element: &Element) -> bool {
    /// Inside of its border.
    const IN: f64 = 2.0;
    let (across, down) = (
        (area.left() + area.right()) / 2.0,
        (area.top() + area.bottom()) / 2.0,
    );
    [
        (across, down),
        (across, area.top() + IN),
        (across, area.bottom() - IN),
        (area.left() + IN, down),
        (area.right() - IN, down),
    ]
    .into_iter()
    .all(|(x, y)| {
        let there = document.element_from_point(x as f32, y as f32);
        there.is_some_and(|there| element.contains(Some(&there)))
    })
}

/// One socket to the transcriber.
struct Wire {
    raw: WebSocket,
    _open: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

impl Wire {
    fn send(&self, frame: &[u8]) -> bool {
        // The browser would keep any number of them, and send them much later.
        let waits = usize::try_from(self.raw.buffered_amount()).unwrap_or(usize::MAX);
        waits <= WAITING * FRAME_BYTES && self.raw.send_with_u8_array(frame).is_ok()
    }

    fn end(self) {
        if self.raw.ready_state() == WebSocket::OPEN {
            let _ = self.raw.send_with_str(END);
        }
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.raw.set_onopen(None);
        self.raw.set_onmessage(None);
        self.raw.set_onclose(None);
        let _ = self.raw.close();
    }
}

struct Held {
    scribe: Scribe,
    shown: Scribing,
    listens: bool,
    stream: Option<MediaStream>,
    tap: Option<Tap>,
    /// Counts the microphones, so that a slow start of an old one is noticed.
    turn: u32,
    /// One is being started.
    starts: bool,
    wire: Option<Wire>,
}

pub struct Voice {
    me: Weak<Self>,
    clerk: Rc<dyn Clerk>,
    held: RefCell<Held>,
}

/// The track itself. Each stream around it is a new one.
pub fn only(stream: &MediaStream) -> Option<MediaStreamTrack> {
    let track = stream.get_tracks().get(0);
    (!track.is_undefined()).then(|| track.unchecked_into())
}

impl Voice {
    #[must_use]
    pub fn new(clerk: Rc<dyn Clerk>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            clerk,
            held: RefCell::new(Held {
                scribe: Scribe::new(js_sys::Math::random),
                shown: Scribing::Off,
                listens: false,
                stream: None,
                tap: None,
                turn: 0,
                starts: false,
                wire: None,
            }),
        })
    }

    /// Lets the rules decide, and does what they say. The page is told last, because it
    /// may ask something at once.
    fn act(&self, decide: impl FnOnce(&mut Scribe, u64) -> Vec<Act>) {
        let acts = decide(&mut self.held.borrow_mut().scribe, now());
        self.carry_out(acts);
    }

    fn carry_out(&self, mut left: Vec<Act>) {
        let mut asked = vec![];
        while !left.is_empty() {
            let mut lost = false;
            for act in core::mem::take(&mut left) {
                match act {
                    Act::Ticket { .. } | Act::Tell { .. } => asked.push(act),
                    Act::Open { line, token } => self.open(line, token),
                    Act::Frame(frame) => {
                        let held = self.held.borrow();
                        if !held.wire.as_ref().is_some_and(|wire| wire.send(&frame)) {
                            lost = true;
                        }
                    }
                    Act::Close => {
                        let wire = self.held.borrow_mut().wire.take();
                        if let Some(wire) = wire {
                            wire.end();
                        }
                    }
                    Act::Listen(on) => self.listen(on),
                }
            }
            if lost {
                let mut held = self.held.borrow_mut();
                held.wire = None;
                left = held.scribe.stuck(now());
            }
        }
        for act in asked {
            match act {
                Act::Ticket { line, transcript } => self.clerk.ticket(line, transcript),
                Act::Tell { transcript, out } => self.clerk.tell(transcript, out),
                _ => {}
            }
        }
        let is_new = {
            let mut held = self.held.borrow_mut();
            let state = held.scribe.state();
            core::mem::replace(&mut held.shown, state) != state
        };
        if is_new {
            self.clerk.changed();
        }
    }

    fn open(&self, line: u32, token: String) {
        let place = web_sys::window().and_then(|window| {
            let place = window.location();
            let secure = place.protocol().ok()? == "https:";
            let host = place.host().ok()?;
            Some(format!(
                "{}://{host}{SOCKET}",
                if secure { "wss" } else { "ws" }
            ))
        });
        let raw = place.and_then(|url| WebSocket::new(&url).ok());
        let Some(raw) = raw else {
            // As if it had been lost. Not from here, because this is a part of an act.
            let me = self.me.clone();
            spawn_local(async move {
                if let Some(voice) = me.upgrade() {
                    voice.act(|scribe, now| scribe.closed(line, LOST, now));
                }
            });
            return;
        };
        let socket = raw.clone();
        let open = Closure::<dyn FnMut()>::new(move || {
            let _ = socket.send_with_str(&hello(&token));
        });
        let me = self.me.clone();
        let message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let (Some(voice), Some(text)) = (me.upgrade(), event.data().as_string()) {
                voice.act(|scribe, now| scribe.message(line, &text, now));
            }
        });
        let me = self.me.clone();
        let close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
            if let Some(voice) = me.upgrade() {
                voice.act(|scribe, now| scribe.closed(line, event.code(), now));
            }
        });
        raw.set_onopen(Some(open.as_ref().unchecked_ref()));
        raw.set_onmessage(Some(message.as_ref().unchecked_ref()));
        raw.set_onclose(Some(close.as_ref().unchecked_ref()));
        self.held.borrow_mut().wire = Some(Wire {
            raw,
            _open: open,
            _message: message,
            _close: close,
        });
    }

    fn listen(&self, on: bool) {
        let mut held = self.held.borrow_mut();
        held.listens = on;
        if let Some(tap) = &held.tap {
            tap.listen(on);
            return;
        }
        drop(held);
        if on {
            self.start();
        }
    }

    /// Reads the microphone of now, if that is wanted and doesn't happen already.
    fn start(&self) {
        let (stream, turn) = {
            let mut held = self.held.borrow_mut();
            let Some(stream) = held.stream.clone() else {
                return;
            };
            if !held.listens || held.starts || held.tap.is_some() {
                return;
            }
            held.starts = true;
            (stream, held.turn)
        };
        let me = self.me.clone();
        let frames = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(voice) = me.upgrade() {
                let frame = Uint8Array::new(&event.data()).to_vec();
                voice.act(|scribe, _| scribe.frame(frame).into_iter().collect());
            }
        });
        let me = self.me.clone();
        spawn_local(async move {
            let opened = Tap::open(&stream, frames).await;
            let Some(voice) = me.upgrade() else { return };
            let is_present = {
                let mut held = voice.held.borrow_mut();
                held.starts = false;
                held.turn == turn
            };
            match opened {
                Ok(tap) if is_present => {
                    let mut held = voice.held.borrow_mut();
                    tap.listen(held.listens);
                    held.tap = Some(tap);
                }
                Err(_) if is_present => voice.act(|scribe, _| scribe.unsupported()),
                // There is another microphone by now.
                _ => voice.start(),
            }
        });
    }
}

impl Writer for Voice {
    fn look(&self, transcript: Option<&Id>, heard: bool) {
        let heard = heard && self.held.borrow().stream.is_some();
        self.act(|scribe, now| scribe.look(transcript, heard, now));
        if transcript.is_none() {
            // The browser may stop reading it then.
            let tap = self.held.borrow_mut().tap.take();
            drop(tap);
        }
    }

    fn microphone(&self, stream: Option<&MediaStream>) {
        let id = |stream: &MediaStream| only(stream).map(|track| track.id());
        {
            let mut held = self.held.borrow_mut();
            if held.stream.as_ref().and_then(id) == stream.and_then(id) {
                return;
            }
            // A stream of its own around the same track, which nobody else changes.
            let own = stream.and_then(only);
            let own = own.map(|track| MediaStream::new_with_tracks(&Array::of1(&track)));
            held.stream = own.and_then(Result::ok);
            held.turn += 1;
            held.tap = None;
        }
        self.start();
    }

    fn sees(&self, seen: bool) {
        self.act(|scribe, now| scribe.sees(seen, now));
    }

    fn tick(&self) {
        let is_dead = {
            let mut held = self.held.borrow_mut();
            let is_dead = held.listens && held.tap.as_ref().is_some_and(Tap::is_dead);
            if is_dead {
                held.tap = None;
            }
            is_dead
        };
        if is_dead {
            self.act(|scribe, _| scribe.unsupported());
        } else {
            self.act(Scribe::tick);
        }
    }

    fn ticket(&self, line: u32, answer: Result<String, Refusal>) {
        self.act(|scribe, now| scribe.ticket(line, answer, now));
    }

    fn told(&self, transcript: &Id, done: bool) {
        self.act(|scribe, now| scribe.told(transcript, done, now));
    }

    fn decided(&self, out: bool) {
        self.act(|scribe, now| scribe.decided(out, now));
    }

    fn keep_out(&self, out: bool) {
        self.act(|scribe, _| scribe.keep_out(out));
    }

    fn again(&self) {
        self.act(Scribe::again);
    }

    fn state(&self) -> Scribing {
        self.held.borrow().shown
    }
}
