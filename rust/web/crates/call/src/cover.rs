//! Puts something behind the person in front of the camera. What is drawn is in `cover.js`,
//! in a thread of its own, and this begins it and takes the pictures there and back. The
//! camera's own track never leaves here: if anything fails, there is no picture at all.
use crate::{
    filter::in_time,
    js,
    sending::{Covering, Filmed, Shaper, copied},
    voice::named,
};
use aulora_client_calls::devices::{BACKGROUNDS, Background, OWN, Uncovered};
use core::cell::{Cell, RefCell};
use js_sys::{Array, Function, Promise, Reflect, Uint8Array};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, BlobPropertyBag, CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement,
    HtmlVideoElement, ImageBitmap, ImageData, MediaStream, MediaStreamTrack, MessageEvent, Url,
    Window, Worker,
};

/// How long it may take until it is ready, in milliseconds.
const PATIENCE: i32 = 20_000;
/// How often a picture is taken where the browser has no stream of them.
const EVERY: i32 = 33;
/// How many pictures in a row may get lost on the way there and back, which takes 3 seconds.
const LOST: u32 = 90;
/// How long the thread has to let go of the camera, in milliseconds.
const GOODBYE: i32 = 1_000;

/// What stands behind the person.
#[derive(Clone)]
pub enum Behind {
    /// The room, blurred.
    Blur { strong: bool },
    /// Colours from one corner to the other.
    Colors([&'static str; 3]),
    /// A picture, as a `data:` address.
    Picture(String),
}

/// What to draw for what somebody chose, or nothing for the room itself. `own` finds their own
/// picture. One that is gone gives way to a blur, and never to the room.
#[must_use]
pub fn behind(background: &Background, own: impl FnOnce() -> Option<String>) -> Option<Behind> {
    let id = match background {
        Background::Room => return None,
        Background::Blur { strong } => return Some(Behind::Blur { strong: *strong }),
        Background::Picture(id) => id,
    };
    let found = if id == OWN {
        own().map(Behind::Picture)
    } else {
        let known = BACKGROUNDS.iter().find(|(name, ..)| name == id);
        known.map(|(_, _, colors)| Behind::Colors(*colors))
    };
    Some(found.unwrap_or(Behind::Blur { strong: true }))
}

/// Hears if it stops after it has begun. Nothing is sent any more then.
pub type Told = Rc<dyn Fn(Uncovered)>;

/// The name of the error if it can't begin. An error of the camera has another.
pub const UNCOVERED: &str = "Uncovered";

/// That error, also for whoever couldn't even load what covers a room.
#[must_use]
pub fn uncovered() -> JsValue {
    js::object(&[("name", UNCOVERED.into())]).into()
}

fn reason(error: &JsValue) -> String {
    error
        .as_string()
        .unwrap_or_else(|| [js::text(error, "name"), js::text(error, "message")].join(": "))
}

/// The same with what went wrong, for whoever looks for the reason. No page shows it.
fn because(error: &JsValue) -> JsValue {
    let failed = uncovered();
    js::set(&failed, "message", &reason(error).into());
    failed
}

#[must_use]
pub fn is_uncovered(error: &JsValue) -> bool {
    js::text(error, "name") == UNCOVERED
}

/// What a `data:` address has in it. A page may not ask for one like for a file.
/// The error says what kind it was and how much of it there is, and nothing of what it shows.
pub fn picture(address: &str) -> Result<Blob, JsValue> {
    let (head, data) = address.split_once(',').unwrap_or_default();
    let kind = head
        .strip_prefix("data:")
        .and_then(|head| head.strip_suffix(";base64"))
        .filter(|kind| kind.starts_with("image/") && !data.is_empty());
    let Some(kind) = kind else {
        let head: String = head.chars().take(40).collect();
        let long = data.len();
        return Err(format!("this isn't a picture: \"{head}\" with {long} letters").into());
    };
    let text = web_sys::window().ok_or(JsValue::UNDEFINED)?.atob(data)?;
    let bytes: Vec<u8> = text.chars().map(|letter| letter as u8).collect();
    let about = BlobPropertyBag::new();
    about.set_type(kind);
    let parts = Array::of1(&Uint8Array::from(&bytes[..]));
    Blob::new_with_u8_array_sequence_and_options(&parts, &about)
}

/// Its pixels. None of this leaves the process of the page: Safari has an `ImageBitmap` and an
/// ordinary canvas in another, out of which it gives nothing on a computer without graphics.
async fn pixels(address: &str) -> Result<ImageData, JsValue> {
    let file = picture(address)?;
    let fails = |what: &'static str| {
        // A whole number: what writes the others is as large as the rest of this part, and the
        // page for guests has it nowhere else.
        let (kind, size) = (file.type_(), file.size() as u64);
        move |error: JsValue| -> JsValue {
            let why = reason(&error);
            format!("a picture of {kind} with {size} bytes, {what}: {why}").into()
        }
    };
    let url = Url::create_object_url_with_blob(&file).map_err(fails("its address"))?;
    let image = HtmlImageElement::new()?;
    image.set_src(&url);
    let decoded = in_time(&image.decode(), PATIENCE).await;
    let _ = Url::revoke_object_url(&url);
    decoded.map_err(fails("decode"))?;
    let (canvas, pen) = canvas(true)?;
    let (width, height) = (image.natural_width(), image.natural_height());
    canvas.set_width(width);
    canvas.set_height(height);
    pen.draw_image_with_html_image_element(&image, 0.0, 0.0)
        .map_err(fails("drawImage"))?;
    pen.get_image_data(0.0, 0.0, width.into(), height.into())
        .map_err(fails("getImageData"))
}

/// `is_read`: whether its pixels are wanted back.
fn canvas(is_read: bool) -> Result<(HtmlCanvasElement, CanvasRenderingContext2d), JsValue> {
    let document = web_sys::window().and_then(|window| window.document());
    let document = document.ok_or(JsValue::UNDEFINED)?;
    let canvas: HtmlCanvasElement = document.create_element("canvas")?.unchecked_into();
    let how = js::object(&[("willReadFrequently", is_read.into())]);
    let pen = canvas.get_context_with_context_options("2d", &how)?;
    let pen = pen.ok_or(JsValue::UNDEFINED)?;
    Ok((canvas, pen.unchecked_into()))
}

/// Both ends of a stream of pictures, where a page has that, and the track that comes out. It
/// goes on at full speed while the page is hidden. Safari has it only in a thread: see `apart`
/// in `cover.js`.
struct Stream {
    ends: JsValue,
    moved: Array,
    made: MediaStreamTrack,
}

fn construct(name: &str, options: &[(&str, JsValue)]) -> Option<JsValue> {
    let maker: Function = js::get(&js_sys::global(), name).dyn_into().ok()?;
    let options = Array::of1(&js::object(options));
    Reflect::construct(&maker, &options).ok()
}

fn stream(raw: &MediaStreamTrack) -> Option<Stream> {
    // Both, before the first takes the track.
    if js::get(&js_sys::global(), "MediaStreamTrackProcessor").is_undefined() {
        return None;
    }
    let made = construct("MediaStreamTrackGenerator", &[("kind", "video".into())])?;
    let given = [("track", raw.into()), ("maxBufferSize", 1.into())];
    let taken = construct("MediaStreamTrackProcessor", &given)?;
    let (readable, writable) = (js::get(&taken, "readable"), js::get(&made, "writable"));
    Some(Stream {
        moved: Array::of2(&readable, &writable),
        ends: js::object(&[("readable", readable), ("writable", writable)]).into(),
        made: made.unchecked_into(),
    })
}

/// The same by hand: a video that nobody sees gives the pictures, and a canvas takes them.
struct Pump {
    window: Window,
    worker: Worker,
    video: HtmlVideoElement,
    canvas: HtmlCanvasElement,
    pen: CanvasRenderingContext2d,
    /// One picture is on its way.
    busy: Cell<bool>,
    /// The time of the last one, to know a new one.
    last: Cell<f64>,
    /// How many in a row came to nothing.
    lost: Cell<u32>,
}

impl Pump {
    fn new(worker: &Worker, raw: &MediaStreamTrack) -> Result<Rc<Self>, JsValue> {
        let window = web_sys::window().ok_or(JsValue::UNDEFINED)?;
        let document = window.document().ok_or(JsValue::UNDEFINED)?;
        let video: HtmlVideoElement = document.create_element("video")?.unchecked_into();
        video.set_muted(true);
        video.set_attribute("playsinline", "")?;
        video.set_src_object(Some(&MediaStream::new_with_tracks(&Array::of1(raw))?));
        let (canvas, pen) = canvas(false)?;
        Ok(Rc::new(Self {
            window,
            worker: worker.clone(),
            video,
            canvas,
            pen,
            busy: Cell::new(false),
            last: Cell::new(-1.0),
            lost: Cell::new(0),
        }))
    }

    fn take(self: &Rc<Self>) {
        let now = self.video.current_time();
        // 2 is `HAVE_CURRENT_DATA`.
        if self.busy.get() || self.video.ready_state() < 2 || now == self.last.get() {
            return;
        }
        let Ok(asked) = self
            .window
            .create_image_bitmap_with_html_video_element(&self.video)
        else {
            return;
        };
        self.busy.set(true);
        self.last.set(now);
        let pump = Rc::clone(self);
        spawn_local(async move {
            let sent = JsFuture::from(asked).await.and_then(|frame| {
                let message = js::object(&[("frame", frame.clone())]);
                pump.worker
                    .post_message_with_transfer(&message, &Array::of1(&frame))
            });
            // The next one can go well.
            if sent.is_err() {
                pump.busy.set(false);
            }
        });
    }

    /// This one is gone. Safari can lose it between a page and a thread, and gives nothing
    /// instead. True if there have been too many.
    fn misses(&self) -> bool {
        self.busy.set(false);
        self.lost.set(self.lost.get() + 1);
        self.lost.get() == LOST
    }

    fn put(&self, done: &ImageBitmap) {
        self.lost.set(0);
        let (width, height) = (done.width(), done.height());
        if self.canvas.width() != width || self.canvas.height() != height {
            self.canvas.set_width(width);
            self.canvas.set_height(height);
        }
        let _ = self.pen.draw_image_with_image_bitmap(done, 0.0, 0.0);
        done.close();
        self.busy.set(false);
    }
}

type Listener = Closure<dyn FnMut(MessageEvent)>;
/// A clock of the page, with what it runs.
type Timer = (i32, Closure<dyn FnMut()>);

struct Covered {
    raw: MediaStreamTrack,
    made: RefCell<Option<MediaStreamTrack>>,
    worker: Worker,
    pump: RefCell<Option<Rc<Pump>>>,
    timer: RefCell<Option<Timer>>,
    message: RefCell<Option<Listener>>,
    /// The thread has a handle to the camera.
    is_shared: Cell<bool>,
}

impl Shaper for Covered {
    fn source(&self) -> &MediaStreamTrack {
        &self.raw
    }
}

impl Drop for Covered {
    fn drop(&mut self) {
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.dismiss();
        if let Some(pump) = self.pump.take() {
            if let Some((timer, _)) = self.timer.take() {
                pump.window.clear_interval_with_handle(timer);
            }
            pump.video.set_src_object(None);
        }
        if let Some(made) = self.made.take() {
            made.stop();
        }
        self.raw.stop();
    }
}

impl Covered {
    /// Ends the thread. One that has the camera too lets go of it first, or the camera could
    /// stay on for a while.
    fn dismiss(&self) {
        let worker = self.worker.clone();
        let end = js::object(&[("end", true.into())]);
        let window = web_sys::window().filter(|_| self.is_shared.get());
        let Some(window) = window.filter(|_| worker.post_message(&end).is_ok()) else {
            return worker.terminate();
        };
        let ends = Closure::once_into_js(move || worker.terminate());
        let _ = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(ends.unchecked_ref(), GOODBYE);
    }
}

fn is(data: &JsValue, what: &str) -> bool {
    !js::get(data, what).is_undefined()
}

async fn begin(raw: MediaStreamTrack, behind: Behind, told: Told) -> Result<Filmed, JsValue> {
    let covered = Covered {
        raw,
        worker: Worker::new(&named("cover").ok_or(JsValue::UNDEFINED)?)?,
        made: RefCell::default(),
        pump: RefCell::default(),
        timer: RefCell::default(),
        message: RefCell::default(),
        is_shared: Cell::default(),
    };
    let program = named("cover-program").ok_or(JsValue::UNDEFINED)?;
    let stream = stream(&covered.raw);
    let pump = if stream.is_some() {
        None
    } else {
        Some(Pump::new(&covered.worker, &covered.raw)?)
    };

    let is_ready = Rc::new(Cell::new(false));
    // What the thread has made of the camera, where it has a stream of its own.
    let theirs = Rc::new(RefCell::new(None::<MediaStreamTrack>));
    let ready = Promise::new(&mut |yes, no| {
        let (is_ready, told, pump) = (Rc::clone(&is_ready), Rc::clone(&told), pump.clone());
        let theirs = Rc::clone(&theirs);
        let hear = Listener::new(move |event: MessageEvent| {
            let data = event.data();
            if is(&data, "done") {
                let Some(pump) = &pump else { return };
                let done = js::get(&data, "done");
                if !done.is_null() {
                    pump.put(done.unchecked_ref());
                } else if pump.misses() {
                    told(Uncovered::Failed);
                }
            } else if is(&data, "ready") {
                is_ready.set(true);
                let track = js::get(&data, "track");
                theirs.replace(track.is_truthy().then(|| track.unchecked_into()));
                let _ = yes.call0(&JsValue::NULL);
            } else if !is_ready.get() {
                let _ = no.call1(&JsValue::NULL, &js::get(&data, "failed"));
            } else {
                told(if is(&data, "slow") {
                    Uncovered::Slow
                } else {
                    Uncovered::Failed
                });
            }
        });
        // An error of the script itself is a message without any of these.
        let hears = hear.as_ref().unchecked_ref();
        covered.worker.set_onmessage(Some(hears));
        covered.worker.set_onerror(Some(hears));
        covered.message.replace(Some(hear));
    });

    let moved = Array::new();
    let what = match behind {
        Behind::Blur { strong } => {
            let strength = if strong { "strong" } else { "light" };
            js::object(&[("blur", strength.into())])
        }
        Behind::Colors(colors) => {
            let colors: Array = colors.into_iter().map(JsValue::from_str).collect();
            js::object(&[("colors", colors.into())])
        }
        Behind::Picture(address) => js::object(&[("picture", pixels(&address).await?.into())]),
    };
    let message = js::object(&[("program", program.into()), ("behind", what.into())]);
    let made = if let Some(stream) = stream {
        js::set(&message, "stream", &stream.ends);
        for end in stream.moved.iter() {
            moved.push(&end);
        }
        Some(stream.made)
    } else {
        None
    };
    covered.made.replace(made);
    // The thread gets a handle of its own if the page has no stream. Not every browser lets a
    // track go there.
    let handle = pump.is_some().then(|| copied(&covered.raw));
    if let Some(handle) = &handle {
        js::set(&message, "track", handle);
        moved.push(handle);
    }
    if let Err(error) = covered.worker.post_message_with_transfer(&message, &moved) {
        let Some(handle) = &handle else {
            return Err(error);
        };
        handle.stop();
        js::set(&message, "track", &JsValue::NULL);
        covered.worker.post_message(&message)?;
    } else {
        covered.is_shared.set(handle.is_some());
    }
    in_time(&ready, PATIENCE).await?;

    if let Some(track) = theirs.take() {
        covered.made.replace(Some(track));
    } else if let Some(pump) = pump {
        JsFuture::from(pump.video.play()?).await?;
        let made = pump.canvas.capture_stream()?.get_video_tracks().get(0);
        covered.made.replace(Some(made.dyn_into()?));
        let takes = Rc::clone(&pump);
        let tick = Closure::<dyn FnMut()>::new(move || takes.take());
        let timer = pump
            .window
            .set_interval_with_callback_and_timeout_and_arguments_0(
                tick.as_ref().unchecked_ref(),
                EVERY,
            )?;
        covered.timer.replace(Some((timer, tick)));
        covered.pump.replace(Some(pump));
    }
    let track = covered.made.borrow().clone();
    Ok(Filmed {
        track: track.ok_or(JsValue::UNDEFINED)?,
        shaper: Some(Box::new(covered)),
    })
}

fn covering(behind: Behind, told: Told) -> Covering {
    Rc::new(move |raw: MediaStreamTrack| {
        let (behind, told) = (behind.clone(), Rc::clone(&told));
        Box::pin(async move {
            // Another handle to the same track. Wherever it failed, the camera is off.
            let camera = Clone::clone(&raw);
            begin(raw, behind, told).await.map_err(|error| {
                camera.stop();
                because(&error)
            })
        })
    })
}

/// Covers a camera. Only few people want it, so it is a part of its own.
pub type MakeCover = fn(Behind, Told) -> Covering;

#[must_use]
pub fn cover() -> MakeCover {
    covering
}
