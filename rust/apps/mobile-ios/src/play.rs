//! The film or the sound that someone plays, with iOS's own player. There is one at most, and it
//! outlives the screens and the rows that show it. The client of `aulora-screens` decides when
//! something plays, and [`follow`] brings the player in line with that after everything that
//! happened.
//!
//! A film has the controls of iOS: the position, the volume, the speed, the full screen, and the
//! captions as the system's settings have them. A sound has a [`Bar`] of its own.
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aulora_media_kind::Leash;
use aulora_player_apple::{Feeder, Source, asset};
use aulora_screens::playing::{Track, clock, spoken_clock};
use aulora_screens::view::Typed;
use aulora_tokens as tokens;
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::theme::{color, label, string};
use aulora_ui_uikit::turn;
use objc2::rc::{Retained, Weak as Kept};
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly as _, class, msg_send};
use objc2_av_foundation::{
    AVAudioTimePitchAlgorithmTimeDomain, AVPlayer, AVPlayerItem, AVPlayerItemStatus,
    AVPlayerTimeControlStatus,
};
use objc2_core_media::CMTime;
use objc2_foundation::ns_string;
use objc2_ui_kit::{
    NSObjectUIAccessibility, UIButton, UIButtonConfiguration, UIControlEvents,
    UIFontTextStyleFootnote, UIImage, UILabel, UILayoutConstraintAxis, UIResponder, UISlider,
    UIStackView, UIStackViewAlignment, UIView, UIViewController,
};

use crate::tile::pin;
use crate::{app, sound, touches};

/// How often somebody looks how far it is, and whether it may go on, in milliseconds. iOS's own
/// controls don't ask before they play.
const OFTEN: u64 = 400;
/// So many looks after it has become quiet, other apps get their sound back. Someone who only
/// goes to another place in it shouldn't hear them meanwhile.
const QUIET: u32 = 3;
/// The least that a finger hits, in points.
const TARGET: f64 = 44.;
/// The shapes that a film is shown in, as height by width. Another one has bars.
const FLATTEST: f64 = 0.4;
const TALLEST: f64 = 1.25;
/// In parts of a second that go well into those of films and sounds.
const PARTS: i32 = 90_000;
/// So near to its end it counts as played to it, in seconds.
const END: f64 = 0.25;

/// How fast a sound can play. The first is as it was recorded.
const SPEEDS: [(f32, &str); 6] = [
    (1., "1×"),
    (1.25, "1.25×"),
    (1.5, "1.5×"),
    (2., "2×"),
    (0.5, "0.5×"),
    (0.75, "0.75×"),
];

thread_local! {
    static NOW: RefCell<Option<Rc<Player>>> = const { RefCell::new(None) };
    /// The number of the player. Looks for an earlier one end by themselves.
    static NUMBER: Cell<u64> = const { Cell::new(0) };
    /// Every place that shows it, the newest last.
    static STAGES: RefCell<Vec<Weak<Stage>>> = const { RefCell::new(Vec::new()) };
}

struct Player {
    /// It goes first, since nobody may wait for a part when the player ends.
    _leash: Leash,
    track: Track,
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    /// iOS's own screen for a film.
    film: Option<Retained<UIViewController>>,
    speed: Cell<usize>,
    /// How many looks ago it became quiet. Nothing once other apps have their sound.
    quiet: Cell<Option<u32>>,
    /// iOS doesn't keep it.
    _feeder: Option<Retained<Feeder>>,
}

impl Player {
    /// Nothing if iOS has none. It doesn't play yet.
    fn open(track: Track, mtm: MainThreadMarker) -> Option<Self> {
        let (reader, leash) = track.coming.open();
        let (asset, feeder) = asset(Source::Parts(reader), &track.kind).ok()?;
        // SAFETY: everything is made and kept on the main thread, the time stretching is one of
        // iOS's constants, and AVPlayerViewController is a UIViewController with these
        // properties.
        let (player, item, film) = unsafe {
            let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
            if let Some(keeps_pitch) = AVAudioTimePitchAlgorithmTimeDomain {
                item.setAudioTimePitchAlgorithm(keeps_pitch);
            }
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            // Only here, and not on a television in the same network.
            player.setAllowsExternalPlayback(false);
            // The captions, and their language, as someone has set them for the whole phone.
            player.setAppliesMediaSelectionCriteriaAutomatically(true);
            let film = if track.kind.is_film {
                let film: Retained<AnyObject> = msg_send![class!(AVPlayerViewController), new];
                let () = msg_send![&*film, setPlayer: &*player];
                // It would go on behind other apps, where nobody asks the client.
                let () = msg_send![&*film, setAllowsPictureInPicturePlayback: false];
                Some(film.downcast::<UIViewController>().ok()?)
            } else {
                None
            };
            (player, item, film)
        };
        Some(Self {
            _leash: leash,
            track,
            player,
            item,
            film,
            speed: Cell::new(0),
            quiet: Cell::new(None),
            _feeder: feeder,
        })
    }

    fn is_playing(&self) -> bool {
        // SAFETY: a plain question to the main thread's own player. It also plays while it waits
        // for a part.
        unsafe { self.player.timeControlStatus() != AVPlayerTimeControlStatus::Paused }
    }

    /// In seconds.
    fn at(&self) -> f64 {
        // SAFETY: as above.
        let at = unsafe { self.item.currentTime().seconds() };
        if at.is_finite() { at.max(0.) } else { 0. }
    }

    /// Nothing while iOS doesn't know it.
    fn length(&self) -> Option<f64> {
        // SAFETY: as above.
        let length = unsafe { self.item.duration().seconds() };
        (length.is_finite() && length > 0.).then_some(length)
    }

    /// Goes on, or begins again after the end.
    fn play(&self) {
        if !app::may_play() {
            return;
        }
        sound::for_playing();
        let is_over = self
            .length()
            .is_some_and(|length| self.at() + END >= length);
        if is_over {
            self.seek(0.);
        }
        // SAFETY: as above.
        unsafe { self.player.setRate(SPEEDS[self.speed.get()].0) };
    }

    fn pause(&self) {
        // SAFETY: as above.
        unsafe { self.player.pause() };
    }

    fn seek(&self, to: f64) {
        // SAFETY: plain numbers for the player. Without room on both sides it goes to this very
        // moment, and not to the next whole picture.
        unsafe {
            let (to, exactly) = (CMTime::with_seconds(to, PARTS), CMTime::new(0, 1));
            self.player
                .seekToTime_toleranceBefore_toleranceAfter(to, exactly, exactly);
        }
    }

    fn next_speed(&self) {
        self.speed.set((self.speed.get() + 1) % SPEEDS.len());
        if self.is_playing() {
            // SAFETY: as above. A new speed starts a player that waits, so only this one gets it.
            unsafe { self.player.setRate(SPEEDS[self.speed.get()].0) };
        }
    }

    /// Lets the music of another app go on, once this has been quiet for a moment.
    fn share_sound(&self) {
        if self.is_playing() {
            self.quiet.set(Some(0));
            return;
        }
        let Some(looks) = self.quiet.get() else {
            return;
        };
        let is_over = looks + 1 >= QUIET;
        self.quiet.set((!is_over).then_some(looks + 1));
        if is_over && !is_in_call() {
            sound::let_others();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // iOS can keep it for longer than this, and it has to be quiet.
        self.pause();
        if let Some(film) = &self.film {
            take_out(film);
        }
        if !is_in_call() {
            if self.quiet.get().is_some() {
                sound::let_others();
            }
            sound::prepare();
        }
    }
}

fn is_in_call() -> bool {
    app::call().is_some_and(|call| call.is_on())
}

fn now() -> Option<Rc<Player>> {
    NOW.with_borrow(Clone::clone)
}

/// Call it after everything that happened. A call that begins can't wait for the next look.
pub fn follow() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let track = app::track();
    if now().is_some_and(|now| Some(&now.track) != track.as_ref()) {
        // Not while it is borrowed, because that calls UIKit.
        let old = NOW.take();
        drop(old);
    }
    if let (Some(track), None) = (track, now()) {
        let Some(new) = Player::open(track, mtm) else {
            // Something is being drawn right now, so it hears of that afterwards.
            return turn::wake(app::no_player);
        };
        let new = Rc::new(new);
        NOW.set(Some(new.clone()));
        // Someone has pressed Play for that.
        new.play();
        NUMBER.set(NUMBER.get() + 1);
        turn::pause(OFTEN, NUMBER.get(), look);
    }
    let Some(now) = now() else { return };
    if !app::may_play() {
        now.pause();
    }
    show(&now);
}

/// Writes down how the player is, for a check that has named a file for it in `AULORA_PLAYS`: one
/// that still waits for its file has the same buttons as one that plays. Only a build for checks
/// knows of this.
#[cfg(debug_assertions)]
fn write_down(now: &Player) {
    let Some(file) = std::env::var_os("AULORA_PLAYS") else {
        return;
    };
    // SAFETY: plain questions to the main thread's own player.
    let (state, status, error) = unsafe {
        let (state, status) = (now.player.timeControlStatus(), now.item.status());
        (state.0, status.0, now.item.error())
    };
    let error = error.map_or_else(String::new, |error| format!("{error:?}"));
    let (kind, at) = (now.track.kind.ending, now.at());
    // In one step, so that nobody finds half of it.
    let part = std::path::Path::new(&file).with_extension("part");
    let text = format!("{kind} {at} {state} {status} {error}");
    if std::fs::write(&part, text).is_ok() {
        let _ = std::fs::rename(part, file);
    }
}

#[cfg(not(debug_assertions))]
fn write_down(_: &Player) {}

/// Pauses it if it may not go on, and says so if it can't.
fn look(number: u64) {
    let Some(now) = now().filter(|_| number == NUMBER.get()) else {
        return;
    };
    write_down(&now);
    // SAFETY: a plain question to the main thread's own player.
    if unsafe { now.item.status() } == AVPlayerItemStatus::Failed {
        app::cannot_play();
        return;
    }
    if !app::may_play() {
        now.pause();
    }
    now.share_sound();
    show(&now);
    turn::pause(OFTEN, number, look);
}

/// Shows it wherever somebody can see it.
fn show(now: &Player) {
    let stages: Vec<Rc<Stage>> = STAGES.with_borrow_mut(|stages| {
        stages.retain(|stage| stage.strong_count() > 0);
        stages.iter().filter_map(Weak::upgrade).collect()
    });
    // UIKit takes a covered screen out of the window.
    let mut seen = stages
        .iter()
        .filter(|stage| stage.view().window().is_some());
    if let Some(film) = &now.film {
        // It can only be in one place. In iOS's full screen no other one is in the window.
        if let Some(Stage::Film(place)) = seen.next_back().map(|stage| &**stage) {
            put(film, place);
        }
        return;
    }
    for stage in seen {
        if let Stage::Sound(bar) = &**stage {
            bar.show(now);
        }
    }
}

fn take_out(film: &UIViewController) {
    film.willMoveToParentViewController(None);
    if let Some(view) = film.view() {
        view.removeFromSuperview();
    }
    film.removeFromParentViewController();
}

fn put(film: &UIViewController, place: &UIView) {
    let Some(view) = film.view() else { return };
    let is_there = view
        .superview()
        .is_some_and(|own| std::ptr::eq(&*own, place));
    if is_there {
        return;
    }
    let mut above: Option<Retained<UIResponder>> = place.nextResponder();
    let screen = loop {
        let Some(own) = above else { return };
        match own.downcast::<UIViewController>() {
            Ok(screen) => break screen,
            Err(own) => above = own.nextResponder(),
        }
    };
    take_out(film);
    screen.addChildViewController(film);
    pin(&view, place, 0., film.mtm());
    film.didMoveToParentViewController(Some(&screen));
}

/// A place that shows what plays, in the row of a message or on the screen of the file. It fills
/// itself once it is in the window, and holds nothing of the player.
pub enum Stage {
    Film(Retained<UIView>),
    Sound(Bar),
}

impl Stage {
    /// `name` is said by VoiceOver where several files stand together.
    pub fn new(track: &Track, name: Option<&str>, mtm: MainThreadMarker) -> Rc<Self> {
        let this = Rc::new(if track.kind.is_film {
            let place = UIView::new(mtm);
            let (wide, high) = track.kind.upright().unwrap_or((16, 9));
            let shape = (f64::from(high) / f64::from(wide.max(1))).clamp(FLATTEST, TALLEST);
            place
                .heightAnchor()
                .constraintEqualToAnchor_multiplier(&place.widthAnchor(), shape)
                .setActive(true);
            Self::Film(place)
        } else {
            Self::Sound(Bar::new(name, mtm))
        });
        STAGES.with_borrow_mut(|stages| stages.push(Rc::downgrade(&this)));
        this
    }

    pub fn view(&self) -> &UIView {
        match self {
            Self::Film(place) => place,
            Self::Sound(bar) => &bar.frame,
        }
    }

    /// What VoiceOver finds here, in this order.
    pub fn parts(&self) -> Vec<&UIView> {
        match self {
            // iOS's controls are in there.
            Self::Film(place) => vec![&**place],
            Self::Sound(bar) => {
                let views: [&UIView; 3] = [&bar.play, &bar.line, &bar.speed];
                views.to_vec()
            }
        }
    }
}

/// The controls of a sound: play, the position, the time and the speed. The phone's own keys have
/// the volume.
pub struct Bar {
    frame: Retained<UIStackView>,
    play: Retained<UIButton>,
    line: Retained<UISlider>,
    time: Retained<UILabel>,
    speed: Retained<UIButton>,
    /// After Play and Pause, for VoiceOver.
    name: String,
    /// Whether it plays, and how fast, as it is shown.
    shown: Cell<Option<(bool, usize)>>,
}

/// Someone presses a control of the row. If the row has only just come there, they meant another
/// one.
fn press(act: fn(&Player)) {
    if touches::meant().is_some() {
        if let Some(instead) = touches::tap(None) {
            app::act(&instead, &Typed::default());
        }
        return;
    }
    if let Some(now) = now() {
        act(&now);
        show(&now);
    }
}

fn button(mtm: MainThreadMarker, run: impl Fn() + 'static) -> Retained<UIButton> {
    let look = UIButtonConfiguration::plainButtonConfiguration(mtm);
    look.setBaseForegroundColor(Some(&color(|p| p.accent_text)));
    let run = action("", None, run, mtm);
    let button = UIButton::buttonWithConfiguration_primaryAction(&look, Some(&run));
    for side in [button.heightAnchor(), button.widthAnchor()] {
        side.constraintGreaterThanOrEqualToConstant(TARGET)
            .setActive(true);
    }
    button
}

impl Bar {
    fn new(name: Option<&str>, mtm: MainThreadMarker) -> Self {
        let play = button(mtm, || {
            press(|now| {
                if now.is_playing() {
                    now.pause();
                } else {
                    now.play();
                }
            });
        });
        let speed = button(mtm, || press(Player::next_speed));
        let line = UISlider::new(mtm);
        line.setAccessibilityLabel(Some(ns_string!("Position")), mtm);
        // Once, where the finger lets go. VoiceOver moves it by a tenth.
        line.setContinuous(false);
        line.setMinimumTrackTintColor(Some(&color(|p| p.accent)));
        line.heightAnchor()
            .constraintGreaterThanOrEqualToConstant(TARGET)
            .setActive(true);
        let sought = {
            let line = Kept::from_retained(&line);
            move || {
                if let (Some(line), Some(now)) = (line.load(), now()) {
                    now.seek(f64::from(line.value()));
                }
            }
        };
        line.addAction_forControlEvents(
            &action("", None, sought, mtm),
            UIControlEvents::ValueChanged,
        );
        // SAFETY: a constant on every iOS.
        let small = unsafe { UIFontTextStyleFootnote };
        let time = label(ns_string!(""), small, 1, |p| p.text_muted, mtm);
        // The line says it too.
        time.setIsAccessibilityElement(false, mtm);
        let below = UIStackView::new(mtm);
        below.setAlignment(UIStackViewAlignment::Center);
        below.setSpacing(f64::from(tokens::space(2)));
        for view in [&*play as &UIView, &time, &speed] {
            below.addArrangedSubview(view);
        }
        let frame = UIStackView::new(mtm);
        frame.setAxis(UILayoutConstraintAxis::Vertical);
        frame.addArrangedSubview(&line);
        frame.addArrangedSubview(&below);
        Self {
            frame,
            play,
            line,
            time,
            speed,
            name: name.map_or_else(String::new, |name| format!(" {name}")),
            shown: Cell::new(None),
        }
    }

    fn show(&self, now: &Player) {
        let mtm = self.frame.mtm();
        let state = (now.is_playing(), now.speed.get());
        if self.shown.replace(Some(state)) != Some(state) {
            let (word, symbol) = if state.0 {
                ("Pause", ns_string!("pause.fill"))
            } else {
                ("Play", ns_string!("play.fill"))
            };
            if let Some(look) = self.play.configuration() {
                look.setImage(UIImage::systemImageNamed(symbol).as_deref());
                self.play.setConfiguration(Some(&look));
            }
            let spoken = string(&format!("{word}{}", self.name));
            self.play.setAccessibilityLabel(Some(&spoken), mtm);
            let speed = SPEEDS[state.1].1;
            if let Some(look) = self.speed.configuration() {
                look.setTitle(Some(&string(speed)));
                self.speed.setConfiguration(Some(&look));
            }
            let spoken = string(&format!("Speed {speed}"));
            self.speed.setAccessibilityLabel(Some(&spoken), mtm);
        }
        let (at, length) = (now.at(), now.length());
        self.line.setEnabled(length.is_some());
        // A finger that is still on it decides.
        if !self.line.isTracking() {
            self.line.setMaximumValue(length.unwrap_or(1.) as f32);
            self.line.setValue(at as f32);
        }
        let (at, length) = (at as u64, length.map(|length| length as u64));
        self.time.setText(Some(&string(&clock(at, length))));
        let spoken = string(&spoken_clock(at, length));
        self.line.setAccessibilityValue(Some(&spoken), mtm);
    }
}
