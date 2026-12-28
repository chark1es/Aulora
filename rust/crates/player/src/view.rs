//! What someone sees and hears of a player: the picture of a film, Play, the position, the
//! volume, and the speed of a recording. Only one plays at a time.

use std::{path::PathBuf, sync::Arc, time::Duration};

use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind as Button, Slide},
};
use gpui::{
    App, Context, Div, FocusHandle, Global, ObjectFit, Render, RenderImage, SharedString, Stateful,
    Task, WeakEntity, Window, div, img, prelude::*, px,
};

use crate::{Frame, Kind, LocalCopy, Look, Order, Player, Problem, Source, State};

/// How often a film is drawn, and how often the position of a sound.
const FILM: Duration = Duration::from_millis(16);
const SOUND: Duration = Duration::from_millis(100);
/// So long it still looks after an order, while nothing plays: a new place has a new picture.
const AFTER_AN_ORDER: Duration = Duration::from_secs(2);
/// The room for a film, and its shape until the first picture is here.
const ROOM: (f32, f32) = (640., 420.);
const SHAPE: (f32, f32) = (640., 360.);
const SPEEDS: [f64; 4] = [1., 1.25, 1.5, 2.];

/// The one that plays, and the volume that somebody chose last.
struct Playing {
    now: Option<WeakEntity<View>>,
    volume: f64,
    /// Copies that another program shows, with the server that each is from. They stay until the
    /// app ends, or until nobody is signed in there. See [`keep_lent`].
    lent: Vec<(Option<SharedString>, LocalCopy)>,
    /// The folder of the app for all copies.
    place: Option<PathBuf>,
}
impl Global for Playing {}

fn playing(cx: &mut App) -> &mut Playing {
    if !cx.has_global::<Playing>() {
        cx.set_global(Playing {
            now: None,
            volume: 1.,
            lent: vec![],
            place: None,
        });
    }
    cx.global_mut::<Playing>()
}

/// The app keeps the copies that a player reads in this folder, and calls [`clear`](crate::clear)
/// for it.
pub fn keep_in(place: PathBuf, cx: &mut App) {
    playing(cx).place = Some(place);
}

/// Where to begin a copy. Without [`keep_in`] it is the system's folder for such things.
pub fn place(cx: &mut App) -> PathBuf {
    let place = playing(cx).place.clone();
    place.unwrap_or_else(std::env::temp_dir)
}

/// Whatever plays anywhere in the app pauses. For a call that begins.
pub fn pause_all(cx: &mut App) {
    let now = playing(cx).now.take();
    if let Some(view) = now.and_then(|view| view.upgrade()) {
        view.update(cx, View::pause);
    }
}

/// Somebody has signed out or deleted an account. What another program shows goes too, except from
/// these servers.
pub fn keep_lent(servers: &[SharedString], cx: &mut App) {
    let is_here = |server: &Option<SharedString>| {
        let server = server.as_ref();
        server.is_some_and(|server| servers.contains(server))
    };
    playing(cx).lent.retain(|(server, _)| is_here(server));
}

/// One file with its controls. Drop it when access to the file ends, and it is silent and
/// its copy is gone.
pub struct View {
    host: Host,
    /// The button that begins to play.
    focus: FocusHandle,
    /// For the IDs of its controls.
    id: SharedString,
    name: SharedString,
    kind: Kind,
    source: Source,
    player: Result<Player, Problem>,
    look: Look,
    picture: Option<Arc<RenderImage>>,
    speed: f64,
    /// Somebody wants to hear it.
    plays: bool,
    /// How long it still looks although nothing moves.
    rest: Duration,
    looks: Option<Task<()>>,
}

impl View {
    /// `kind` is from [`crate::look_at`] for a finished copy, or from [`crate::Coming::look_at`]
    /// for one that is still coming. Then call [`Self::arrived`] once all of it is here. Nothing
    /// plays yet. Its button for that has the keyboard whenever `focus` has it.
    pub fn new(
        host: Host,
        focus: FocusHandle,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        source: impl Into<Source>,
        kind: Kind,
        cx: &mut Context<Self>,
    ) -> Self {
        let source = source.into();
        let volume = playing(cx).volume;
        let mut player = Player::open(&source, &kind);
        if let Ok(player) = &mut player {
            player.order(Order::Volume(volume));
        }
        cx.on_release(|this, cx| {
            if let Some(picture) = this.picture.take() {
                // A window can be drawing it right now.
                cx.defer(move |cx| cx.drop_image(picture, None));
            }
        })
        .detach();
        let mut view = Self {
            host,
            focus,
            id: id.into(),
            name: name.into(),
            kind,
            source,
            player,
            look: Look::default(),
            picture: None,
            speed: 1.,
            plays: false,
            rest: AFTER_AN_ORDER,
            looks: None,
        };
        view.watch(cx);
        view
    }

    /// Whether it plays a copy that isn't whole yet.
    pub fn is_coming(&self) -> bool {
        matches!(self.source, Source::Coming(_))
    }

    /// All of it is here. A player that has begun with the parts goes on with them. One that
    /// couldn't begins again, since some files only play as a whole on some systems.
    pub fn arrived(&mut self, copy: LocalCopy, cx: &mut Context<Self>) {
        if !self.is_coming() {
            return;
        }
        if let Ok(player) = &mut self.player {
            self.look = player.look();
        }
        self.source = Source::Here(copy);
        let failed = self.player.is_err() || self.look.problem.is_some();
        if failed || self.look.state == State::Opening {
            let (at, speed) = (self.look.at, self.speed);
            self.player = Player::open(&self.source, &self.kind);
            self.look = Look {
                at,
                ..Look::default()
            };
            let volume = playing(cx).volume;
            self.order(Order::Volume(volume), cx);
            if speed != 1. {
                self.order(Order::Speed(speed), cx);
            }
            if at > 0. {
                self.order(Order::Seek(at), cx);
            }
            if self.plays {
                self.order(Order::Play, cx);
            }
        }
        cx.notify();
    }

    /// How far it is.
    pub fn look(&self) -> &Look {
        &self.look
    }

    /// How wide and high the picture of a film is drawn. A list has to know when that changes.
    pub fn room(&self) -> (f32, f32) {
        if !self.kind.is_film || self.problem().is_some() {
            return (0., 0.);
        }
        let shown = self.picture.as_ref().map(|picture| {
            let size = picture.size(0);
            (size.width.0 as f32, size.height.0 as f32)
        });
        let stored = self.kind.upright();
        let stored = stored.map(|(wide, high)| (wide as f32, high as f32));
        room(shown.or(stored).unwrap_or(SHAPE))
    }

    pub fn play(&mut self, cx: &mut Context<Self>) {
        let own = cx.weak_entity();
        let (other, volume) = {
            let playing = playing(cx);
            (playing.now.replace(own.clone()), playing.volume)
        };
        let other = other.filter(|other| *other != own);
        if let Some(other) = other.and_then(|other| other.upgrade()) {
            other.update(cx, Self::pause);
        }
        // Somebody may have changed it at another one.
        self.order(Order::Volume(volume), cx);
        self.order(Order::Play, cx);
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.order(Order::Pause, cx);
    }

    fn turn(&mut self, cx: &mut Context<Self>) {
        if self.look.state == State::Playing {
            self.pause(cx);
        } else {
            self.play(cx);
        }
    }

    fn order(&mut self, order: Order, cx: &mut Context<Self>) {
        match order {
            Order::Play => self.plays = true,
            Order::Pause => self.plays = false,
            Order::Seek(_) | Order::Volume(_) | Order::Speed(_) => {}
        }
        let Ok(player) = &mut self.player else { return };
        player.order(order);
        match order {
            // It shows at once what someone has done, and the player follows.
            Order::Seek(to) => self.look.at = to,
            Order::Play => self.look.state = State::Playing,
            Order::Pause if self.look.state == State::Playing => self.look.state = State::Paused,
            Order::Speed(speed) => self.speed = speed,
            Order::Volume(volume) => playing(cx).volume = volume,
            Order::Pause => {}
        }
        self.rest = AFTER_AN_ORDER;
        self.watch(cx);
        cx.notify();
    }

    /// Looks again and again, as long as something can change.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if self.looks.is_some() || self.player.is_err() {
            return;
        }
        let every = if self.kind.is_film { FILM } else { SOUND };
        self.looks = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(every).await;
                let goes_on = this.update(cx, |this, cx| {
                    let goes_on = this.look_again(every, cx);
                    if !goes_on {
                        this.looks = None;
                    }
                    goes_on
                });
                if !goes_on.unwrap_or_default() {
                    return;
                }
            }
        }));
    }

    fn look_again(&mut self, every: Duration, cx: &mut Context<Self>) -> bool {
        let Ok(player) = &mut self.player else {
            return false;
        };
        let look = player.look();
        let frame = player.frame();
        if look != self.look {
            self.look = look;
            cx.notify();
        }
        if let Some(picture) = frame.and_then(drawable) {
            // Each window keeps it on its graphics card until someone says otherwise.
            if let Some(last) = self.picture.replace(picture) {
                cx.defer(move |cx| cx.drop_image(last, None));
            }
            cx.notify();
        }
        if self.look.problem.is_some() {
            return false;
        }
        if matches!(self.look.state, State::Opening | State::Playing) {
            self.rest = AFTER_AN_ORDER;
            return true;
        }
        self.rest = self.rest.saturating_sub(every);
        !self.rest.is_zero()
    }

    fn problem(&self) -> Option<Problem> {
        let problem = self.player.as_ref().err();
        let problem = problem.or(self.look.problem.as_ref()).cloned()?;
        // Once all of it is here, it is tried again. Without a player that changes nothing.
        let is_early = self.is_coming() && problem != Problem::Nothing;
        (!is_early).then_some(problem)
    }

    fn control_id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("{name}.{}", self.id))
    }

    /// Another program can have what this one can't play. The copy ends as its content says,
    /// so it opens as sound or video and never starts a program.
    fn open_elsewhere(&self, cx: &mut Context<Self>) {
        let Source::Here(copy) = &self.source else {
            return;
        };
        let server = self.host.server(cx);
        playing(cx).lent.push((server, copy.clone()));
        cx.open_with_system(copy.path());
    }

    fn film(&self, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let (wide, high) = self.room();
        let does = if self.look.state == State::Playing {
            "Pause"
        } else {
            "Play"
        };
        let id = self.control_id("film");
        kit::frame(colors, id, format!("{does} the film {}", self.name))
            // The button below does the same for the keyboard.
            .tab_stop(false)
            .w(px(wide))
            .h(px(high))
            .max_w_full()
            .overflow_hidden()
            .bg(kit::color(colors.surface_2))
            .children(
                self.picture
                    .clone()
                    .map(|picture| img(picture).size_full().object_fit(ObjectFit::Contain)),
            )
            .on_click(cx.listener(|this, _, _, cx| this.turn(cx)))
    }

    fn controls(&self, volume: f64, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let does = match self.look.state {
            State::Playing => "Pause",
            State::Ended => "Play again",
            State::Opening | State::Paused => "Play",
        };
        let length = self.look.length;
        let place = match length {
            Some(length) => format!("{} of {}", clock(self.look.at), clock(length)),
            None => clock(self.look.at),
        };
        let slide = |at: f64, most: f64, step: f64| Slide { at, most, step };
        let this = cx.weak_entity();
        let seek = move |to: f64, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.order(Order::Seek(to), cx));
        };
        let this = cx.weak_entity();
        let louder = move |to: f64, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.order(Order::Volume(to), cx));
        };
        let position = length.map(|length| {
            let id = self.control_id("position");
            let words = format!("Position in {}", self.name);
            let slide = slide(self.look.at, length, 5.);
            kit::slider(colors, id, words, place.clone(), slide, seek).flex_1()
        });
        let loud = format!("{} percent", (volume * 100.).round());
        let speed = next_speed(self.speed);
        div()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .child(
                kit::button(colors, self.control_id("play"), does, Button::Other, true)
                    .aria_label(format!("{does} {}", self.name))
                    // A given handle says by itself whether Tab stops there.
                    .track_focus(&self.focus.clone().tab_stop(true))
                    .on_click(cx.listener(|this, _, _, cx| this.turn(cx))),
            )
            .children(position)
            .child(kit::note(colors, self.control_id("time"), place).flex_none())
            .when(!self.kind.is_film, |x| {
                let words = format!("{}×", self.speed);
                let spoken = format!("Speed {}, change it to {speed}", self.speed);
                let id = self.control_id("speed");
                x.child(
                    kit::button(colors, id, words, Button::Quiet, true)
                        .aria_label(spoken)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.order(Order::Speed(speed), cx);
                        })),
                )
            })
            .child(
                kit::slider(
                    colors,
                    self.control_id("volume"),
                    "Volume",
                    loud,
                    slide(volume, 1., 0.1),
                    louder,
                )
                .w(px(72.))
                .flex_none(),
            )
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let volume = playing(cx).volume;
        let colors = self.host.colors(cx);
        let problem = self.problem();
        let plays = problem.is_none();
        let lacks = self.look.lacks.clone().filter(|_| plays);
        let lacks = lacks.map(|what| (Problem::Missing(what), false));
        let words = problem.map(|problem| (problem, true)).or(lacks);
        let is_whole = !self.is_coming();
        let words = words.map(|(words, problem)| {
            let elsewhere = kit::button(
                colors,
                self.control_id("elsewhere"),
                "Open with another app",
                Button::Other,
                true,
            );
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(kit::status(
                    colors,
                    self.control_id("cannot"),
                    words.to_string(),
                    problem,
                ))
                .children(is_whole.then(|| {
                    elsewhere
                        .aria_label(format!("Open {} with another app", self.name))
                        .on_click(cx.listener(|this, _, _, cx| this.open_elsewhere(cx)))
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .max_w(px(ROOM.0))
            .children((plays && self.kind.is_film).then(|| self.film(cx)))
            .children(plays.then(|| self.controls(volume, cx)))
            .children(words)
    }
}

fn next_speed(now: f64) -> f64 {
    let next = SPEEDS.into_iter().find(|speed| *speed > now);
    next.unwrap_or(SPEEDS[0])
}

/// The largest size with this shape in the room for it. Small films stay small.
fn room((wide, high): (f32, f32)) -> (f32, f32) {
    let by = (ROOM.0 / wide.max(1.)).min(ROOM.1 / high.max(1.)).min(1.);
    (wide.max(1.) * by, high.max(1.) * by)
}

fn drawable(frame: Frame) -> Option<Arc<RenderImage>> {
    let picture = image::RgbaImage::from_raw(frame.wide, frame.high, frame.bytes)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

/// As people read a time.
fn clock(seconds: f64) -> String {
    let all = seconds.max(0.) as u64;
    let (hours, minutes, seconds) = (all / 3_600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_people_write_them() {
        assert_eq!(clock(0.4), "0:00");
        assert_eq!(clock(72.9), "1:12");
        assert_eq!(clock(3_725.), "1:02:05");
        assert_eq!(clock(-1.), "0:00");
    }

    #[test]
    fn speeds_go_round() {
        let next = SPEEDS.map(next_speed);
        assert_eq!(next, [1.25, 1.5, 2., 1.]);
    }

    #[test]
    fn a_film_fits_and_keeps_its_shape() {
        assert_eq!(room((1_280., 720.)), (640., 360.));
        assert_eq!(room((720., 1_680.)), (180., 420.));
        assert_eq!(room((320., 240.)), (320., 240.));
    }
}
