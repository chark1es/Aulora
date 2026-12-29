//! The film or the sound that someone plays, with Android's own player. It outlives the screen
//! that shows it, so a rotation doesn't interrupt it. The client of `aulora-screens` decides
//! when something plays, and [`follow`] brings the player in line with that after everything
//! that happened. All of it runs on the main thread, except for the first look into the file and
//! for reading it: see `callbacks::play`.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicI64, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use aulora_media_kind::{Leash, Reader};
use aulora_screens::playing::Track;
use aulora_ui_android::Host;
use jni::{
    Env,
    errors::Result,
    refs::{Global, Reference as _},
    sys::{jfloat, jint, jlong},
};

use crate::{
    android::*,
    app::{self, App},
    net::{NEWS, waker, with_env},
    voice,
};

/// Stands in a [`WindowListener`] where the number of a call's picture would be.
pub const FILM: jlong = -1;

// Values of public constants in the Android SDK.
const USAGE_MEDIA: jint = 1;
const CONTENT_TYPE_MOVIE: jint = 3;
const AUDIOFOCUS_REQUEST_FAILED: jint = 0;
/// Something short, such as a notification. Android makes the player less loud by itself.
const AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK: jint = -3;
/// To this very moment, and not to the next whole picture.
const SEEK_CLOSEST: jint = 3;
/// Captions in the file that Android draws nowhere by itself.
const MEDIA_TRACK_TYPE_TIMEDTEXT: jint = 3;
const CAPTIONING_SERVICE: &str = "captioning";

/// How fast it can play. The first is as it was recorded.
pub const SPEEDS: [(f32, &str); 6] = [
    (1., "1×"),
    (1.25, "1.25×"),
    (1.5, "1.5×"),
    (2., "2×"),
    (0.5, "0.5×"),
    (0.75, "0.75×"),
];

/// What Android's player reads, by the number of the file. It asks in threads of its own.
static FILES: Mutex<BTreeMap<jlong, Reader>> = Mutex::new(BTreeMap::new());

fn files() -> MutexGuard<'static, BTreeMap<jlong, Reader>> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn reader(file: jlong) -> Option<Reader> {
    files().get(&file).cloned()
}

/// Android's player doesn't read it any more.
pub fn close(file: jlong) {
    files().remove(&file);
}

/// How captions look, as someone has set it for the whole phone.
#[derive(Clone, Debug)]
pub struct Captions {
    pub ink: jint,
    pub back: jint,
    /// How much larger the letters are than usual.
    pub scale: jfloat,
    /// In three letters. Nothing if any will do.
    language: Option<String>,
}

type Media = Global<MediaPlayer<'static>>;

/// A file that someone has looked into. There is no player if Android can't play it.
struct Ready {
    file: jlong,
    track: Track,
    leash: Leash,
    captions: Option<Captions>,
    media: Option<Media>,
}

/// What plays now, if anything does.
pub struct Desk {
    ready: Receiver<Ready>,
    sender: Sender<Ready>,
    /// Somebody looks into this one.
    opening: RefCell<Option<Track>>,
    now: RefCell<Option<Rc<Player>>>,
    /// Where a film is drawn, by the number of the view.
    window: RefCell<Option<(jint, Global<SurfaceHolder<'static>>)>>,
}

impl Desk {
    pub fn new() -> Self {
        let (sender, ready) = channel();
        Self {
            ready,
            sender,
            opening: RefCell::default(),
            now: RefCell::default(),
            window: RefCell::default(),
        }
    }

    pub fn player(&self) -> Option<Rc<Player>> {
        self.now.borrow().clone()
    }
}

pub struct Player {
    /// What its listeners call it. Below zero, as nobody else's.
    file: jlong,
    media: Media,
    track: Track,
    /// Nobody may wait for a part when the player ends, so this goes first.
    leash: RefCell<Option<Leash>>,
    /// In milliseconds. Zero if it doesn't say.
    pub length: jint,
    speed: Cell<usize>,
    /// Nothing if someone wants none, or if there are none in the file.
    pub captions: Option<Captions>,
    caption: RefCell<String>,
    sound: Option<Sound>,
    /// Whether other apps are quiet for this one.
    holds: Cell<bool>,
    /// It has given up in the middle.
    is_broken: Cell<bool>,
}

/// What it has of the phone's sound.
struct Sound {
    manager: Global<AudioManager<'static>>,
    request: Global<AudioFocusRequest<'static>>,
    /// Hears when a headset is pulled out.
    routes: Global<AudioRouteListener<'static>>,
}

/// Android throws where the player isn't in the right state. Then it does nothing.
fn calm<T>(env: &mut Env, what: Result<T>) -> Option<T> {
    if what.is_err() {
        env.exception_clear();
    }
    what.ok()
}

fn attributes<'local>(env: &mut Env<'local>) -> Result<AudioAttributes<'local>> {
    AudioAttributesBuilder::new(env)?
        .set_usage(env, USAGE_MEDIA)?
        .set_content_type(env, CONTENT_TYPE_MOVIE)?
        .build(env)
}

/// Nothing while captions are off for the whole phone.
fn captions(env: &mut Env, context: &Context) -> Result<Option<Captions>> {
    let name = env.new_string(CAPTIONING_SERVICE)?;
    let manager = context.get_system_service(env, &name)?;
    let manager = env.cast_local::<CaptioningManager>(manager)?;
    if !manager.is_enabled(env)? {
        return Ok(None);
    }
    let style = manager.get_user_style(env)?;
    let locale = manager.get_locale(env)?;
    let language = if locale.is_null() {
        None
    } else {
        // Android throws for a language that has no such name.
        let language = locale.get_language_of_three(env);
        let language = calm(env, language);
        language.and_then(|own| own.try_to_string(env).ok())
    };
    Ok(Some(Captions {
        ink: style.ink(env)?,
        back: style.back(env)?,
        scale: manager.get_font_scale(env)?,
        language,
    }))
}

/// The captions in this language, or else the first ones.
fn choose_captions(env: &mut Env, media: &MediaPlayer, wanted: &Captions) -> Result<bool> {
    let tracks = media.get_track_info(env)?;
    let mut chosen = None;
    for at in 0..tracks.len(env)? {
        let track = tracks.get_element(env, at)?;
        if track.get_track_type(env)? != MEDIA_TRACK_TYPE_TIMEDTEXT {
            continue;
        }
        let language = track.get_language(env)?;
        let language = language.try_to_string(env)?;
        if wanted.language.as_ref() == Some(&language) {
            chosen = Some(at);
            break;
        }
        chosen = chosen.or(Some(at));
    }
    if let Some(at) = chosen {
        media.select_track(env, at as jint)?;
    }
    Ok(chosen.is_some())
}

/// Reads as much of the file as the player needs to begin, and waits for that. `captions` stay if
/// there are any.
fn open(
    env: &mut Env,
    source: &FileSource,
    listener: &CaptionListener,
    captions: &mut Option<Captions>,
) -> Result<Media> {
    let media = MediaPlayer::new(env)?;
    let attributes = attributes(env)?;
    media.set_audio_attributes(env, &attributes)?;
    media.set_on_timed_text_listener(env, listener)?;
    let opened = media
        .set_data_source(env, source)
        .and_then(|()| media.prepare(env));
    if let Err(error) = opened {
        env.exception_clear();
        media.release(env)?;
        return Err(error);
    }
    if let Some(wanted) = captions {
        let found = choose_captions(env, &media, wanted);
        if calm(env, found) != Some(true) {
            *captions = None;
        }
    }
    env.new_global_ref(&media)
}

impl Sound {
    fn new(env: &mut Env, context: &Context, file: jlong) -> Result<Self> {
        let name = env.new_string(voice::AUDIO_SERVICE)?;
        let manager = context.get_system_service(env, &name)?;
        let manager = env.cast_local::<AudioManager>(manager)?;
        let attributes = attributes(env)?;
        let listener = AudioFocusListener::new(env, file, 0)?;
        // Music of another app goes on by itself afterwards.
        let request = AudioFocusRequestBuilder::new(env, voice::AUDIOFOCUS_GAIN_TRANSIENT)?
            .set_audio_attributes(env, &attributes)?
            .set_on_audio_focus_change_listener(env, &listener)?
            .build(env)?;
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let routes = AudioRouteListener::new(env, file, 0)?;
        manager.register_audio_device_callback(env, &routes, &handler)?;
        Ok(Self {
            manager: env.new_global_ref(&manager)?,
            request: env.new_global_ref(&request)?,
            routes: env.new_global_ref(&routes)?,
        })
    }
}

impl Player {
    pub fn is_playing(&self, env: &mut Env) -> bool {
        let playing = self.media.is_playing(env);
        calm(env, playing).unwrap_or(false)
    }

    /// In milliseconds.
    pub fn position(&self, env: &mut Env) -> jint {
        let position = self.media.get_current_position(env);
        calm(env, position).unwrap_or_default().max(0)
    }

    /// Goes on, or begins again after the end.
    pub fn play(&self, env: &mut Env) {
        /// So near to its end it counts as played to it, in milliseconds.
        const END: jint = 250;
        if self.length > END && self.position(env) >= self.length - END {
            self.seek(env, 0);
        }
        if let Some(sound) = &self.sound {
            let answer = sound.manager.request_audio_focus(env, &sound.request);
            if calm(env, answer) == Some(AUDIOFOCUS_REQUEST_FAILED) {
                // Someone is on the phone.
                return;
            }
            self.holds.set(true);
        }
        let started = self.media.start(env);
        if calm(env, started).is_none() {
            self.is_broken.set(true);
            self.share_sound(env);
            return;
        }
        self.set_speed(env);
    }

    pub fn pause(&self, env: &mut Env) {
        if self.is_playing(env) {
            let paused = self.media.pause(env);
            calm(env, paused);
        }
        self.share_sound(env);
    }

    /// Other apps may be heard again.
    fn share_sound(&self, env: &mut Env) {
        if !self.holds.replace(false) {
            return;
        }
        if let Some(sound) = &self.sound {
            let given = sound
                .manager
                .abandon_audio_focus_request(env, &sound.request);
            calm(env, given);
        }
    }

    pub fn is_broken(&self) -> bool {
        self.is_broken.get()
    }

    pub fn seek(&self, env: &mut Env, to: jint) {
        let sought = self.media.seek_to(env, to.into(), SEEK_CLOSEST);
        calm(env, sought);
        // The next one comes with its time.
        self.caption.take();
    }

    /// What is said right now. Empty for nothing.
    pub fn caption(&self) -> String {
        self.caption.borrow().clone()
    }

    pub fn speed(&self) -> &'static str {
        SPEEDS[self.speed.get()].1
    }

    pub fn next_speed(&self, env: &mut Env) {
        self.speed.set((self.speed.get() + 1) % SPEEDS.len());
        // A new speed starts a player that waits.
        if self.is_playing(env) {
            self.set_speed(env);
        }
    }

    fn set_speed(&self, env: &mut Env) {
        let speed = SPEEDS[self.speed.get()].0;
        let set = PlaybackParams::new(env)
            .and_then(|params| params.set_speed(env, speed))
            .and_then(|params| self.media.set_playback_params(env, &params));
        calm(env, set);
    }

    /// The phone doesn't go to sleep while a film plays in there.
    fn draw_into(&self, env: &mut Env, window: &SurfaceHolder) {
        let drawn = self
            .media
            .set_display(env, window)
            .and_then(|()| self.media.set_screen_on_while_playing(env, true));
        calm(env, drawn);
        if !self.is_playing(env) {
            // Otherwise the new window stays black until it goes on.
            let at = self.position(env);
            let sought = self.media.seek_to(env, at.into(), SEEK_CLOSEST);
            calm(env, sought);
        }
    }

    fn end(&self, env: &mut Env) {
        drop(self.leash.take());
        self.pause(env);
        if let Some(sound) = &self.sound {
            let left = sound
                .manager
                .unregister_audio_device_callback(env, &sound.routes);
            calm(env, left);
        }
        let released = self.media.release(env);
        calm(env, released);
        close(self.file);
    }
}

/// Brings the player in line with what the client says. Whether it wants to be asked again
/// soon, because time goes on for it.
pub fn follow(env: &mut Env, app: &Rc<App>) -> Result<bool> {
    let desk = &app.playing;
    let (track, may_play) = app.track();
    let old = desk
        .now
        .borrow_mut()
        .take_if(|now| Some(&now.track) != track.as_ref());
    if let Some(old) = old {
        old.end(env);
    }
    let Some(track) = track else {
        desk.opening.take();
        return Ok(false);
    };
    if let Some(now) = desk.player() {
        let was_playing = now.is_playing(env);
        if !may_play {
            now.pause(env);
        } else if !was_playing {
            // It has come to its end.
            now.share_sound(env);
        }
        // Once more after that, so that the button says it too. Then nothing wakes the phone.
        return Ok(may_play || was_playing);
    }
    if desk.opening.borrow().as_ref() != Some(&track) {
        look_into(env, app, track)?;
    }
    Ok(false)
}

/// Android reads the file for that, and parts of it can still be on their way. So it happens in a
/// thread of its own.
fn look_into(env: &mut Env, app: &App, track: Track) -> Result<()> {
    static LAST: AtomicI64 = AtomicI64::new(0);
    // Without a screen nobody could have asked for it.
    let Some(host) = app.front() else {
        return Ok(());
    };
    let desk = &app.playing;
    desk.opening.replace(Some(track.clone()));
    let file = LAST.fetch_sub(1, Relaxed) - 1;
    let wanted = if track.kind.is_film {
        let found = captions(env, host.activity.as_ref());
        calm(env, found).flatten()
    } else {
        None
    };
    // A thread that Rust made doesn't find classes of the app.
    let source = FileSource::new(env, file, 0)?;
    let source = env.new_global_ref(&source)?;
    let listener = CaptionListener::new(env, file, 0)?;
    let listener = env.new_global_ref(&listener)?;
    let wake = waker(env, NEWS)?;
    let (reader, leash) = track.coming.open();
    files().insert(file, reader);
    let sender = desk.sender.clone();
    let mut ready = Ready {
        file,
        track,
        leash,
        captions: wanted,
        media: None,
    };
    let begun = thread::Builder::new().name("play".into()).spawn(move || {
        let captions = &mut ready.captions;
        ready.media = with_env(|env| open(env, &source, &listener, captions)).ok();
        // The app never lets go of the other end.
        let _ = sender.send(ready);
        wake();
    });
    if begun.is_err() {
        // The phone has no room for another thread. Someone can press Play again.
        close(file);
        desk.opening.take();
    }
    Ok(())
}

/// Takes what is ready. False if Android can't play what the client has.
pub fn take_ready(env: &mut Env, app: &Rc<App>) -> bool {
    let desk = &app.playing;
    let mut can_play = true;
    for ready in desk.ready.try_iter() {
        let is_wanted = desk.opening.borrow().as_ref() == Some(&ready.track);
        let (track, may_play) = app.track();
        let is_wanted = is_wanted && track.as_ref() == Some(&ready.track);
        if is_wanted {
            desk.opening.take();
        }
        let Ready {
            file,
            track,
            leash,
            captions,
            media,
        } = ready;
        let Some(media) = media else {
            close(file);
            can_play &= !is_wanted;
            continue;
        };
        if !is_wanted {
            // Someone has gone on meanwhile.
            drop(leash);
            let released = media.release(env);
            calm(env, released);
            close(file);
            continue;
        }
        let length = media.get_duration(env);
        let sound = app.front().and_then(|host| {
            let sound = Sound::new(env, host.activity.as_ref(), file);
            calm(env, sound)
        });
        let player = Player {
            file,
            media,
            track,
            leash: RefCell::new(Some(leash)),
            length: calm(env, length).unwrap_or_default().max(0),
            speed: Cell::new(0),
            captions,
            caption: RefCell::default(),
            sound,
            holds: Cell::new(false),
            is_broken: Cell::new(false),
        };
        if let Some((_, window)) = &*desk.window.borrow() {
            player.draw_into(env, window);
        }
        if may_play {
            player.play(env);
            can_play &= !player.is_broken();
        }
        desk.now.replace(Some(Rc::new(player)));
    }
    can_play
}

/// Whether a callback is about what someone plays.
pub fn is_mine(file: jlong) -> bool {
    file < 0
}

/// The player that plays now, if a callback can still be about it.
fn now() -> Option<Rc<Player>> {
    app::running()?.playing.player()
}

/// Another app wants to be heard. It doesn't go on by itself afterwards: someone presses Play.
pub fn focus_changed(env: &mut Env, change: jint) -> Result<()> {
    if change >= 0 || change == AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK {
        return Ok(());
    }
    if let Some(now) = now() {
        now.pause(env);
    }
    Host::refresh_all(env)
}

/// A headset or a speaker has gone. Nobody around should hear what was only for its ears.
pub fn unplugged(env: &mut Env) -> Result<()> {
    if let Some(now) = now() {
        now.pause(env);
    }
    Host::refresh_all(env)
}

pub fn caption(env: &mut Env, file: jlong, words: String) -> Result<()> {
    if let Some(now) = now().filter(|now| now.file == file) {
        now.caption.replace(words);
    }
    Host::refresh_all(env)
}

/// There is a view that a film can be drawn into.
pub fn window_there(env: &mut Env, view: jint, window: &SurfaceHolder) -> Result<()> {
    let Some(app) = app::running() else {
        return Ok(());
    };
    let kept = env.new_global_ref(window)?;
    let old = app.playing.window.replace(Some((view, kept)));
    drop(old);
    if let Some(now) = app.playing.player() {
        now.draw_into(env, window);
    }
    Ok(())
}

/// Android takes it away as soon as this returns. A newer one can be there already.
pub fn window_gone(env: &mut Env, view: jint) {
    let Some(app) = app::running() else { return };
    let desk = &app.playing;
    let old = desk.window.borrow_mut().take_if(|(own, _)| *own == view);
    if let Some(now) = desk.player().filter(|_| old.is_some()) {
        let drawn = now.media.set_display(env, SurfaceHolder::null());
        calm(env, drawn);
    }
}
