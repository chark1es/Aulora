//! GStreamer, as every desktop has it for its own films. It is looked for while the app runs,
//! so the app starts without it. All of it lives in one thread, see `thread`.

use std::{
    ffi::{CStr, CString, c_char, c_double, c_int, c_uint, c_ulong, c_void},
    io,
    ptr::{null, null_mut},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use libloading::Library;

use super::Input;
use crate::{Engine, Frame, Kind, Look, Order, Problem, State, WIDE};
use aulora_media_kind::Reader;

/// Any of its objects.
type Object = *mut c_void;

const SECOND: f64 = 1e9;
const FORMAT_TIME: c_int = 3;
const STATE_NULL: c_int = 1;
const STATE_PAUSED: c_int = 3;
const STATE_PLAYING: c_int = 4;
const STATE_FAILED: c_int = 0;
/// Drop what waits, and go to this very moment.
const SEEK_FLUSH_EXACTLY: c_int = 1 | 2;
const SEEK_SET: c_int = 1;
const SEEK_NONE: c_int = 0;
const MESSAGE_END: c_int = 1;
const MESSAGE_ERROR: c_int = 1 << 1;
const MESSAGE_ELEMENT: c_int = 1 << 15;
/// The first picture is there, or the one of a new place.
const MESSAGE_THERE: c_int = 1 << 21;

/// `source-setup` of the player: itself, its source, and what is ours.
type SourceThere = unsafe extern "C" fn(Object, Object, *mut c_void);
type LetGo = unsafe extern "C" fn(*mut c_void);
type LetGoClosure = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// `GstAppSrcCallbacks`, which has had this size in all versions 1.x.
#[repr(C)]
struct Callbacks {
    need: Option<unsafe extern "C" fn(Object, c_uint, *mut c_void)>,
    enough: Option<unsafe extern "C" fn(Object, *mut c_void)>,
    seek: Option<unsafe extern "C" fn(Object, u64, *mut c_void) -> c_int>,
    _more: [*mut c_void; 4],
}

/// The beginning of a message, which has been the same in all versions 1.x.
#[repr(C)]
struct Message {
    /// `GstMiniObject`: type, count, two numbers and five pointers.
    _object: [u64; 8],
    kind: c_int,
}

struct Libraries {
    core: Library,
    app: Library,
    help: Library,
    object: Library,
    glib: Library,
}

macro_rules! library {
    ($($from:ident $name:ident($($type:ty),*) $(-> $back:ty)?;)*) => {
        /// The functions that are used, under their own names.
        struct Gst { $($name: unsafe extern "C" fn($($type),*) $(-> $back)?,)* }

        impl Gst {
            /// Nothing if one of the libraries or functions isn't there.
            fn find() -> Option<Self> {
                // SAFETY: these libraries do nothing when they are loaded, and stay for as
                // long as the app runs. The types are those of their headers.
                // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
                unsafe {
                    let load = |name: &str| Library::new(name).ok();
                    let from = Libraries {
                        core: load("libgstreamer-1.0.so.0")?,
                        app: load("libgstapp-1.0.so.0")?,
                        help: load("libgstpbutils-1.0.so.0")?,
                        object: load("libgobject-2.0.so.0")?,
                        glib: load("libglib-2.0.so.0")?,
                    };
                    let found = Self { $($name: {
                        let name = concat!(stringify!($name), "\0");
                        *from
                            .$from
                            .get::<unsafe extern "C" fn($($type),*) $(-> $back)?>(name.as_bytes())
                            .ok()?
                    },)* };
                    std::mem::forget(from);
                    Some(found)
                }
            }
        }
    };
}

library! {
    core gst_init_check(*mut c_int, *mut *mut *mut c_char, *mut *mut c_void) -> c_int;
    core gst_element_factory_make(*const c_char, *const c_char) -> Object;
    core gst_util_set_object_arg(Object, *const c_char, *const c_char);
    core gst_filename_to_uri(*const c_char, *mut *mut c_void) -> *mut c_char;
    core gst_element_set_state(Object, c_int) -> c_int;
    core gst_element_get_bus(Object) -> Object;
    core gst_element_query_position(Object, c_int, *mut i64) -> c_int;
    core gst_element_query_duration(Object, c_int, *mut i64) -> c_int;
    core gst_element_seek(Object, c_double, c_int, c_int, c_int, i64, c_int, i64) -> c_int;
    core gst_bus_pop(Object) -> *mut Message;
    core gst_mini_object_unref(*mut c_void);
    core gst_object_unref(Object);
    core gst_object_ref_sink(Object) -> Object;
    core gst_sample_get_caps(Object) -> Object;
    core gst_sample_get_buffer(Object) -> Object;
    core gst_caps_get_structure(Object, c_uint) -> Object;
    core gst_structure_get_int(Object, *const c_char, *mut c_int) -> c_int;
    core gst_buffer_get_size(Object) -> usize;
    core gst_buffer_extract(Object, usize, *mut c_void, usize) -> usize;
    core gst_buffer_new_allocate(Object, usize, *mut c_void) -> Object;
    core gst_buffer_fill(Object, usize, *const c_void, usize) -> usize;
    app gst_app_sink_try_pull_sample(Object, u64) -> Object;
    app gst_app_sink_try_pull_preroll(Object, u64) -> Object;
    app gst_app_src_set_callbacks(Object, *const Callbacks, *mut c_void, Option<LetGo>);
    app gst_app_src_push_buffer(Object, Object) -> c_int;
    app gst_app_src_end_of_stream(Object) -> c_int;
    help gst_is_missing_plugin_message(*mut Message) -> c_int;
    help gst_missing_plugin_message_get_description(*mut Message) -> *mut c_char;
    object g_object_set_property(Object, *const c_char, *const Value);
    object g_object_get_type() -> usize;
    object g_value_init(*mut Value, usize) -> *mut Value;
    object g_value_set_object(*mut Value, Object);
    object g_value_unset(*mut Value);
    object g_signal_connect_data(
        Object, *const c_char, SourceThere, *mut c_void, Option<LetGoClosure>, c_int
    ) -> c_ulong;
    glib g_free(*mut c_void);
}

/// `GValue`, which is empty while it is zero.
#[repr(C)]
#[derive(Default)]
struct Value([u64; 3]);

/// The libraries, started once. Looking through what is installed can take a second.
fn gst() -> Option<&'static Gst> {
    static FOUND: OnceLock<Option<Gst>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let gst = Gst::find()?;
        // SAFETY: it takes nothing from the command line, and says whether it could start.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let starts = unsafe { (gst.gst_init_check)(null_mut(), null_mut(), null_mut()) };
        (starts != 0).then_some(gst)
    });
    found.as_ref()
}

/// Gives the player the parts of a file as they come. GStreamer asks from a thread of its own,
/// which may wait.
struct Feeder {
    gst: &'static Gst,
    reader: Reader,
    at: AtomicU64,
}

/// What it gets if it names no number, and the most at once. A description isn't larger.
const SOME: usize = 64 * 1024;
const MOST: usize = 64 * 1024 * 1024;

impl Feeder {
    /// The next bytes. None are left at the end.
    fn next(&self, wanted: usize) -> io::Result<Vec<u8>> {
        let at = self.at.load(Relaxed);
        let rest = self.reader.size().saturating_sub(at);
        let rest = usize::try_from(rest).unwrap_or(usize::MAX);
        let mut bytes = vec![0; wanted.min(MOST).min(rest)];
        let count = self.reader.fill(at, &mut bytes)?;
        self.at.store(at + count as u64, Relaxed);
        Ok(bytes)
    }
}

/// The player has made its source. It reads like a file, at any place.
unsafe extern "C" fn source_there(_: Object, source: Object, feeder: *mut c_void) {
    // SAFETY: `feeder` is the one of `Feeder::give`, and lives as long as the player. The
    // source is live, copies the callbacks, and gives its own share back with `let_go`.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe {
        let own = feeder.cast_const().cast::<Feeder>();
        let Feeder { gst, reader, .. } = &*own;
        let Ok(size) = CString::new(reader.size().to_string()) else {
            return;
        };
        gst.set(source, c"stream-type", c"random-access");
        gst.set(source, c"size", &size);
        Arc::increment_strong_count(own);
        let callbacks = Callbacks {
            need: Some(needs),
            enough: None,
            seek: Some(goes),
            _more: [null_mut(); 4],
        };
        (gst.gst_app_src_set_callbacks)(source, &raw const callbacks, feeder, Some(let_go));
    }
}

unsafe extern "C" fn needs(source: Object, wanted: c_uint, feeder: *mut c_void) {
    // SAFETY: `feeder` lives until `let_go`, which comes after the last of these calls. The
    // buffer is new, as large as what is written into it, and the source takes it over.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe {
        let feeder = &*feeder.cast_const().cast::<Feeder>();
        let gst = feeder.gst;
        let wanted = match wanted {
            0 | c_uint::MAX => SOME,
            wanted => wanted as usize,
        };
        let bytes = match feeder.next(wanted) {
            // The player is on its way to another place, and asks again from there. If the
            // file ended here, it would believe that.
            Err(why) if why.kind() == io::ErrorKind::Interrupted => return,
            bytes => bytes.unwrap_or_default(),
        };
        if bytes.is_empty() {
            (gst.gst_app_src_end_of_stream)(source);
            return;
        }
        let buffer = (gst.gst_buffer_new_allocate)(null_mut(), bytes.len(), null_mut());
        if buffer.is_null() {
            (gst.gst_app_src_end_of_stream)(source);
            return;
        }
        (gst.gst_buffer_fill)(buffer, 0, bytes.as_ptr().cast(), bytes.len());
        (gst.gst_app_src_push_buffer)(source, buffer);
    }
}

unsafe extern "C" fn goes(_: Object, to: u64, feeder: *mut c_void) -> c_int {
    // SAFETY: as above.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let feeder = unsafe { &*feeder.cast_const().cast::<Feeder>() };
    feeder.at.store(to, Relaxed);
    1
}

unsafe extern "C" fn let_go(feeder: *mut c_void) {
    // SAFETY: the share that `source_there` or `Feeder::give` has made, once.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe { Arc::decrement_strong_count(feeder.cast_const().cast::<Feeder>()) };
}

unsafe extern "C" fn let_go_closure(feeder: *mut c_void, _: *mut c_void) {
    // SAFETY: as above.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe { let_go(feeder) };
}

impl Feeder {
    /// From then on `playbin` reads from here.
    fn give(self: &Arc<Self>, playbin: Object) {
        let own = Arc::into_raw(self.clone()).cast_mut().cast();
        // SAFETY: a live player, and its own signal with the arguments that it has. The share
        // goes back with the signal.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            (self.gst.g_signal_connect_data)(
                playbin,
                c"source-setup".as_ptr(),
                source_there,
                own,
                Some(let_go_closure),
                0,
            );
        }
        self.gst.set(playbin, c"uri", c"appsrc://");
    }
}

pub struct Linux {
    gst: &'static Gst,
    /// If the file is still coming.
    feeder: Option<Arc<Feeder>>,
    /// The whole player, and the end where pictures come out. The player owns the second.
    playbin: Object,
    pictures: Object,
    bus: Object,
    kind: Kind,
    speed: f64,
    plays: bool,
    is_there: bool,
    /// Where someone wants to go before it is there.
    waits: Option<f64>,
    has_ended: bool,
    lacks: Option<String>,
    problem: Option<Problem>,
}

impl Gst {
    fn make(&self, name: &CStr) -> Option<Object> {
        // SAFETY: the name ends with a zero. Without a name of its own it gets a number.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let made = unsafe { (self.gst_element_factory_make)(name.as_ptr(), null()) };
        (!made.is_null()).then_some(made)
    }

    /// Reads the value from text, as in GStreamer's own command line.
    fn set(&self, object: Object, name: &CStr, value: &CStr) {
        // SAFETY: a live object and two texts that end with a zero.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { (self.gst_util_set_object_arg)(object, name.as_ptr(), value.as_ptr()) };
    }

    /// Gives an element to another one, which owns it from then on.
    fn put(&self, object: Object, name: &CStr, element: Object) {
        let mut value = Value::default();
        // SAFETY: two live objects and an empty value, which is emptied again.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            (self.g_value_init)(&raw mut value, (self.g_object_get_type)());
            (self.g_value_set_object)(&raw mut value, element);
            (self.g_object_set_property)(object, name.as_ptr(), &raw const value);
            (self.g_value_unset)(&raw mut value);
        }
    }

    /// Takes over a text of GLib.
    fn text(&self, text: *mut c_char) -> Option<CString> {
        if text.is_null() {
            return None;
        }
        // SAFETY: it ends with a zero, and is ours to free once it is copied.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let own = CStr::from_ptr(text).to_owned();
            (self.g_free)(text.cast());
            Some(own)
        }
    }
}

impl Linux {
    pub fn open(input: Input, kind: &Kind) -> Result<Self, Problem> {
        let gst = gst().ok_or(Problem::Nothing)?;
        let (address, reader) = match input {
            Input::File(path) => {
                let path = path.to_str().and_then(|path| CString::new(path).ok());
                let path = path.ok_or(Problem::Unread)?;
                // SAFETY: a whole path that ends with a zero. It returns nothing for any other.
                // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
                let address = unsafe { (gst.gst_filename_to_uri)(path.as_ptr(), null_mut()) };
                (Some(gst.text(address).ok_or(Problem::Unread)?), None)
            }
            Input::Parts(reader) => (None, Some(reader)),
        };
        let playbin = gst.make(c"playbin").ok_or(Problem::Nothing)?;
        // SAFETY: new elements belong to nobody. This one is ours until `drop`.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { (gst.gst_object_ref_sink)(playbin) };
        // SAFETY: a live element. The bus is ours too.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let bus = unsafe { (gst.gst_element_get_bus)(playbin) };
        let feeder = reader.map(|reader| {
            let at = AtomicU64::new(0);
            Arc::new(Feeder { gst, reader, at })
        });
        let mut opened = Self {
            gst,
            feeder,
            playbin,
            pictures: null_mut(),
            bus,
            kind: kind.clone(),
            speed: 1.,
            plays: false,
            is_there: false,
            waits: None,
            has_ended: false,
            lacks: None,
            problem: None,
        };
        // Without the subtitles, since those would be drawn into the picture.
        gst.set(playbin, c"flags", c"video+audio+soft-volume+deinterlace");
        if let Some(address) = &address {
            gst.set(playbin, c"uri", address);
        }
        if let Some(feeder) = &opened.feeder {
            feeder.give(playbin);
        }
        let sink = if kind.is_film {
            c"appsink"
        } else {
            c"fakesink"
        };
        let pictures = gst.make(sink).ok_or(Problem::Nothing)?;
        if kind.is_film {
            let caps = format!(
                "video/x-raw,format=BGRA,pixel-aspect-ratio=1/1,width=[1,{WIDE}],height=[1,{WIDE}]"
            );
            let caps = CString::new(caps).map_err(|_| Problem::Nothing)?;
            gst.set(pictures, c"caps", &caps);
            // Only the newest one counts, at the time when it is due.
            gst.set(pictures, c"max-buffers", c"1");
            gst.set(pictures, c"drop", c"true");
            opened.pictures = pictures;
        }
        gst.put(playbin, c"video-sink", pictures);
        // Voices keep their pitch at another speed. Without it they don't, and still play.
        if let Some(stretch) = gst.make(c"scaletempo") {
            gst.put(playbin, c"audio-filter", stretch);
        }
        opened.go(STATE_PAUSED);
        Ok(opened)
    }

    fn go(&mut self, state: c_int) {
        // SAFETY: a live element.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let went = unsafe { (self.gst.gst_element_set_state)(self.playbin, state) };
        if went == STATE_FAILED && self.problem.is_none() {
            // What it says about that is still on the bus, and counts more.
            self.listen();
            if self.problem.is_none() {
                self.problem = Some(Problem::Missing(self.kind.words()));
            }
        }
    }

    fn ask(&self, question: unsafe extern "C" fn(Object, c_int, *mut i64) -> c_int) -> Option<f64> {
        let mut time = 0;
        // SAFETY: a live element, and a number that lives longer than the call.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let knows = unsafe { question(self.playbin, FORMAT_TIME, &raw mut time) } != 0;
        (knows && time >= 0).then_some(time as f64 / SECOND)
    }

    fn seek(&mut self, to: f64) {
        if !self.is_there {
            self.waits = Some(to);
            return;
        }
        self.has_ended = false;
        if let Some(feeder) = &self.feeder {
            // It can't go anywhere while it waits for a part of the old place.
            feeder.reader.turn();
        }
        let to = (to * SECOND) as i64;
        // SAFETY: a live element and plain numbers. The end stays where it is.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let goes = unsafe {
            (self.gst.gst_element_seek)(
                self.playbin,
                self.speed,
                FORMAT_TIME,
                SEEK_FLUSH_EXACTLY,
                SEEK_SET,
                to,
                SEEK_NONE,
                -1,
            )
        };
        if goes == 0 && self.feeder.is_some() && self.problem.is_none() {
            // It has lost its place. The view begins again once all of it is here.
            self.problem = Some(Problem::Broken);
        }
    }

    /// Takes what the player has said meanwhile.
    fn listen(&mut self) {
        loop {
            // SAFETY: a live bus. The message is ours until it is given back.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            let message = unsafe { (self.gst.gst_bus_pop)(self.bus) };
            if message.is_null() {
                return;
            }
            // SAFETY: a live message begins like this.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            match unsafe { (*message).kind } {
                MESSAGE_END => self.has_ended = true,
                MESSAGE_THERE => {
                    self.is_there = true;
                    if let Some(to) = self.waits.take() {
                        self.seek(to);
                    }
                }
                MESSAGE_ERROR => {
                    // If something is missing, that has come before.
                    let missing = self.lacks.take().map(Problem::Missing);
                    let seen = self.is_there.then_some(Problem::Broken);
                    let problem = missing.or(seen);
                    let problem = problem.unwrap_or_else(|| Problem::Missing(self.kind.words()));
                    if self.problem.is_none() {
                        self.problem = Some(problem);
                    }
                }
                MESSAGE_ELEMENT => self.miss(message),
                _ => {}
            }
            // SAFETY: nobody uses it any more.
            // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
            unsafe { (self.gst.gst_mini_object_unref)(message.cast()) };
        }
    }

    /// GStreamer says in words which decoder isn't installed, such as "H.265 (Main Profile)
    /// decoder". The names from the file are shorter, so they go first.
    fn miss(&mut self, message: *mut Message) {
        // SAFETY: a live message, and the text is ours.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let words = unsafe {
            if (self.gst.gst_is_missing_plugin_message)(message) == 0 {
                return;
            }
            (self.gst.gst_missing_plugin_message_get_description)(message)
        };
        let words = self.gst.text(words);
        let words = words.map(|words| words.to_string_lossy().into_owned());
        let words = words.unwrap_or_default();
        let known = self.kind.codecs.iter().find(|codec| {
            let name = codec.split(' ').next().unwrap_or_default();
            words.contains(name)
        });
        let what = known.map_or_else(|| self.kind.words(), |codec| (*codec).to_owned());
        if self.lacks.is_none() {
            self.lacks = Some(what);
        }
    }

    /// Takes over a picture, whose points stand without a gap.
    fn picture(&self, sample: Object) -> Option<Frame> {
        let (gst, mut wide, mut high) = (self.gst, 0, 0);
        // SAFETY: a live sample. What is in it lives as long, and it is copied before the
        // sample goes. The copy says how much of it there was.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let caps = (gst.gst_sample_get_caps)(sample);
            let buffer = (gst.gst_sample_get_buffer)(sample);
            let frame = (!caps.is_null() && !buffer.is_null()).then(|| {
                let about = (gst.gst_caps_get_structure)(caps, 0);
                (gst.gst_structure_get_int)(about, c"width".as_ptr(), &raw mut wide);
                (gst.gst_structure_get_int)(about, c"height".as_ptr(), &raw mut high);
                let (wide, high) = (u32::try_from(wide).ok()?, u32::try_from(high).ok()?);
                let size = wide as usize * high as usize * 4;
                if size == 0 || (gst.gst_buffer_get_size)(buffer) < size {
                    return None;
                }
                let mut bytes = vec![0_u8; size];
                let into = bytes.as_mut_ptr().cast();
                let copied = (gst.gst_buffer_extract)(buffer, 0, into, size);
                (copied == size).then_some(Frame { wide, high, bytes })
            });
            (gst.gst_mini_object_unref)(sample);
            frame.flatten()
        }
    }
}

impl Engine for Linux {
    fn order(&mut self, order: Order) {
        match order {
            Order::Play => {
                if self.has_ended {
                    self.seek(0.);
                }
                self.plays = true;
                self.go(STATE_PLAYING);
            }
            Order::Pause => {
                self.plays = false;
                self.go(STATE_PAUSED);
            }
            Order::Seek(to) => self.seek(to),
            Order::Volume(volume) => {
                if let Ok(volume) = CString::new(format!("{volume:.3}")) {
                    self.gst.set(self.playbin, c"volume", &volume);
                }
            }
            Order::Speed(speed) => {
                self.speed = speed;
                // A speed belongs to a place, so it goes to the one where it is.
                let at = self.ask(self.gst.gst_element_query_position);
                self.seek(at.unwrap_or_default());
            }
        }
    }

    fn look(&mut self) -> Look {
        self.listen();
        let state = if !self.is_there {
            State::Opening
        } else if self.has_ended {
            State::Ended
        } else if self.plays {
            State::Playing
        } else {
            State::Paused
        };
        let at = self.ask(self.gst.gst_element_query_position);
        let length = self.ask(self.gst.gst_element_query_duration);
        Look {
            state,
            at: at.unwrap_or_default(),
            length: length.filter(|length| *length > 0.),
            lacks: self.lacks.clone(),
            problem: self.problem.clone(),
        }
    }

    fn frame(&mut self) -> Option<Frame> {
        if self.pictures.is_null() {
            return None;
        }
        // SAFETY: a live end of the player. Neither waits.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let sample = unsafe {
            let first = (self.gst.gst_app_sink_try_pull_preroll)(self.pictures, 0);
            let next = (self.gst.gst_app_sink_try_pull_sample)(self.pictures, 0);
            if next.is_null() {
                first
            } else {
                if !first.is_null() {
                    (self.gst.gst_mini_object_unref)(first);
                }
                next
            }
        };
        if sample.is_null() {
            return None;
        }
        self.picture(sample)
    }
}

impl Drop for Linux {
    fn drop(&mut self) {
        // SAFETY: both are ours, and nobody uses them after that. It has to stand still
        // before it goes.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            (self.gst.gst_element_set_state)(self.playbin, STATE_NULL);
            (self.gst.gst_object_unref)(self.bus);
            (self.gst.gst_object_unref)(self.playbin);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_media_kind::{samples, while_it_comes};
    use std::{
        io::Cursor,
        time::{Duration, Instant},
    };

    /// CI installs GStreamer and sets this, so that nobody takes a missing player for a success.
    const MUST: &str = "AULORA_GSTREAMER";

    #[test]
    fn a_sound_is_there_while_it_comes() {
        if gst().is_none() {
            assert!(std::env::var_os(MUST).is_none(), "GStreamer isn't here");
            return;
        }
        let sound = samples::silence();
        let kind = aulora_media_kind::look_at(&mut Cursor::new(&sound)).unwrap();
        let look = while_it_comes("gstreamer", &sound, 1_000, move |reader| {
            let mut player = Linux::open(Input::Parts(reader), &kind).unwrap();
            let begins = Instant::now();
            loop {
                let look = player.look();
                if look.state != State::Opening || look.problem.is_some() {
                    return look;
                }
                assert!(begins.elapsed() < Duration::from_secs(40), "{look:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        assert_eq!((look.state, look.problem), (State::Paused, None));
        assert!(
            (look.length.unwrap() - 0.25).abs() < 0.01,
            "{:?}",
            look.length
        );
    }
}
