//! The film or the sound that someone plays, with Android's own player. It outlives the screen
//! that shows it, so a rotation doesn't interrupt it. The client of `aulora-screens` decides
//! when something plays, and [`follow`] brings the player in line with that after everything
//! that happened. All of it runs on the main thread, except for the first look into the file.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use aulora_media_kind::Kind;
use jni::{
    Env,
    errors::Result,
    refs::{Global, Reference as _},
    sys::{jint, jlong},
};

use crate::{
    android::*,
    app::App,
    net::{NEWS, waker, with_env},
    voice,
};

// Values of public constants in the Android SDK.
const USAGE_MEDIA: jint = 1;
const CONTENT_TYPE_MOVIE: jint = 3;
const AUDIOFOCUS_REQUEST_FAILED: jint = 0;
/// To this very moment, and not to the next whole picture.
const SEEK_CLOSEST: jint = 3;

/// How fast it can play. The first is as it was recorded.
pub const SPEEDS: [(f32, &str); 6] = [
    (1., "1×"),
    (1.25, "1.25×"),
    (1.5, "1.5×"),
    (2., "2×"),
    (0.5, "0.5×"),
    (0.75, "0.75×"),
];

/// A copy that someone has looked into, by its name. Nothing if Android can't play it.
type Ready = (PathBuf, Option<Global<MediaPlayer<'static>>>);

/// What plays now, if anything does.
pub struct Desk {
    ready: Receiver<Ready>,
    sender: Sender<Ready>,
    /// Somebody looks into this copy.
    opening: RefCell<Option<PathBuf>>,
    now: RefCell<Option<Rc<Player>>>,
}

impl Desk {
    pub fn new() -> Self {
        let (sender, ready) = channel();
        Self {
            ready,
            sender,
            opening: RefCell::default(),
            now: RefCell::default(),
        }
    }

    pub fn player(&self) -> Option<Rc<Player>> {
        self.now.borrow().clone()
    }
}

pub struct Player {
    media: Global<MediaPlayer<'static>>,
    path: PathBuf,
    pub kind: Kind,
    /// In milliseconds. Zero if it doesn't say.
    pub length: jint,
    speed: Cell<usize>,
    /// The number of the screen that it draws into.
    screen: Cell<Option<jlong>>,
    /// Asks other apps to be quiet meanwhile.
    focus: Option<Focus>,
}

type Focus = (
    Global<AudioManager<'static>>,
    Global<AudioFocusRequest<'static>>,
);

/// Android throws where the player isn't in the right state. Then it does nothing.
fn calm<T>(env: &mut Env, what: Result<T>) -> Option<T> {
    if what.is_err() {
        env.exception_clear();
    }
    what.ok()
}

fn open(env: &mut Env, path: &Path) -> Result<Global<MediaPlayer<'static>>> {
    let media = MediaPlayer::new(env)?;
    let attributes = attributes(env)?;
    media.set_audio_attributes(env, &attributes)?;
    let path = env.new_string(&*path.to_string_lossy())?;
    let opened = media
        .set_data_source(env, &path)
        .and_then(|()| media.prepare(env));
    if let Err(error) = opened {
        env.exception_clear();
        media.release(env)?;
        return Err(error);
    }
    env.new_global_ref(&media)
}

fn attributes<'local>(env: &mut Env<'local>) -> Result<AudioAttributes<'local>> {
    AudioAttributesBuilder::new(env)?
        .set_usage(env, USAGE_MEDIA)?
        .set_content_type(env, CONTENT_TYPE_MOVIE)?
        .build(env)
}

fn focus(env: &mut Env, context: &Context) -> Result<Focus> {
    let name = env.new_string(voice::AUDIO_SERVICE)?;
    let manager = context.get_system_service(env, &name)?;
    let manager = env.cast_local::<AudioManager>(manager)?;
    let attributes = attributes(env)?;
    let request = AudioFocusRequestBuilder::new(env, voice::AUDIOFOCUS_GAIN_TRANSIENT)?
        .set_audio_attributes(env, &attributes)?
        .build(env)?;
    Ok((env.new_global_ref(&manager)?, env.new_global_ref(&request)?))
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
        if let Some((manager, request)) = &self.focus {
            let answer = manager.request_audio_focus(env, request);
            if calm(env, answer) == Some(AUDIOFOCUS_REQUEST_FAILED) {
                // Someone is on the phone.
                return;
            }
        }
        let started = self.media.start(env);
        calm(env, started);
        self.set_speed(env);
    }

    pub fn pause(&self, env: &mut Env) {
        if !self.is_playing(env) {
            return;
        }
        let paused = self.media.pause(env);
        calm(env, paused);
        self.give_focus_back(env);
    }

    fn give_focus_back(&self, env: &mut Env) {
        if let Some((manager, request)) = &self.focus {
            let given = manager.abandon_audio_focus_request(env, request);
            calm(env, given);
        }
    }

    pub fn seek(&self, env: &mut Env, to: jint) {
        let sought = self.media.seek_to(env, to.into(), SEEK_CLOSEST);
        calm(env, sought);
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

    /// Draws into this view from now on, once Android has made its surface. `screen` is its
    /// number, because each has a surface of its own.
    pub fn draw_into(&self, env: &mut Env, screen: jlong, view: &SurfaceView) {
        if self.screen.get() == Some(screen) {
            return;
        }
        let drawn = view.get_holder(env).and_then(|holder| {
            let surface = holder.get_surface(env)?;
            let is_there = !surface.is_null() && surface.is_valid(env)?;
            if is_there {
                self.media.set_display(env, &holder)?;
            }
            Ok(is_there)
        });
        if calm(env, drawn) == Some(true) {
            self.screen.set(Some(screen));
        }
    }

    /// Android has taken the surface away, as it does behind another app.
    pub fn draw_nowhere(&self, env: &mut Env) {
        if self.screen.take().is_some() {
            let drawn = self.media.set_display(env, SurfaceHolder::null());
            calm(env, drawn);
        }
    }

    fn end(&self, env: &mut Env) {
        self.pause(env);
        self.give_focus_back(env);
        let released = self.media.release(env);
        calm(env, released);
    }
}

/// Brings the player in line with what the client says. Whether it wants to be asked again
/// soon, because time goes on for it.
pub fn follow(env: &mut Env, app: &Rc<App>) -> Result<bool> {
    let desk = &app.playing;
    let (track, may_play) = app.track();
    let path = track.as_ref().map(|track| &track.path);
    let old = desk.now.borrow_mut().take_if(|now| Some(&now.path) != path);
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
            now.draw_nowhere(env);
        }
        // Once more after that, so that the button says it too. Then nothing wakes the phone.
        return Ok(may_play || was_playing);
    }
    if desk.opening.borrow().as_ref() != Some(&track.path) {
        desk.opening.replace(Some(track.path.clone()));
        look_into(env, desk, track.path)?;
    }
    Ok(false)
}

/// Android reads the file for that, so it happens in a thread of its own.
fn look_into(env: &mut Env, desk: &Desk, path: PathBuf) -> Result<()> {
    let (sender, wake) = (desk.sender.clone(), waker(env, NEWS)?);
    let otherwise = (path.clone(), None);
    let begun = thread::Builder::new().name("play".into()).spawn(move || {
        let media = with_env(|env| open(env, &path)).ok();
        // The app never lets go of the other end.
        let _ = sender.send((path, media));
        wake();
    });
    if begun.is_err() {
        let _ = desk.sender.send(otherwise);
        waker(env, NEWS)?();
    }
    Ok(())
}

/// Takes what is ready. False if Android can't play what the client has.
pub fn take_ready(env: &mut Env, app: &Rc<App>) -> bool {
    let desk = &app.playing;
    let mut can_play = true;
    for (path, media) in desk.ready.try_iter() {
        let is_wanted = desk.opening.borrow().as_ref() == Some(&path);
        let (track, may_play) = app.track();
        let track = track.filter(|track| is_wanted && track.path == path);
        match (track, media) {
            (Some(track), Some(media)) => {
                desk.opening.take();
                let length = media.get_duration(env);
                let focus = app.front().and_then(|host| {
                    let asked = focus(env, host.activity.as_ref());
                    calm(env, asked)
                });
                let player = Player {
                    media,
                    path,
                    kind: track.kind,
                    length: calm(env, length).unwrap_or_default().max(0),
                    speed: Cell::new(0),
                    screen: Cell::new(None),
                    focus,
                };
                if may_play {
                    player.play(env);
                }
                desk.now.replace(Some(Rc::new(player)));
            }
            (Some(_), None) => {
                desk.opening.take();
                can_play = false;
            }
            // Someone has gone on meanwhile.
            (None, Some(media)) => {
                let released = media.release(env);
                calm(env, released);
            }
            (None, None) => {}
        }
    }
    can_play
}
