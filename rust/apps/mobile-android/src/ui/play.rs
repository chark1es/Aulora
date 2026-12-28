//! The controls of a film or a sound: play, the position, the speed and the full screen. The
//! phone's own keys have the volume. A [`crate::play`] behind them goes on when the screen or the
//! row is built again.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use aulora_media_kind::Kind;
use aulora_screens::{
    pictures::What,
    playing::{clock, spoken_clock},
    view::{Action, Typed},
};
use aulora_tokens::Size;
use aulora_ui_android::{Host, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use crate::{
    android::*,
    app::App,
    play::{self, Captions, Player},
};

// Numbers of the controls. No screen that shows them has others there.
const PLAY: jint = 90;
const SPEED: jint = 91;
const FULL: jint = 92;
/// The size of captions as Android has them, in sp.
const CAPTION: f32 = 18.;

thread_local! {
    /// Another number for each view of a film, so that a late word about an old one is known.
    static VIEWS: Cell<jint> = const { Cell::new(0) };
}

/// Where the controls stand.
pub struct Spot<'a> {
    /// The file, by its account.
    pub file: (u64, What),
    /// Said after Play and Pause where several files stand together.
    pub name: Option<&'a str>,
    /// How much room a film has, in pixels. Nothing if it is elsewhere, as large as the window.
    pub most: Option<(f32, f32)>,
}

pub struct Controls {
    file: (u64, What),
    name: String,
    /// Only the full screen has none beside it.
    is_full: bool,
    play: Global<Button<'static>>,
    speed: Global<Button<'static>>,
    line: Global<SeekBar<'static>>,
    time: Global<TextView<'static>>,
    caption: Option<Caption>,
    /// Where this put the line. If it is elsewhere, someone has moved it.
    put: Cell<jint>,
    said: RefCell<(String, String, String)>,
}

/// How large a film of this shape is in there. A small one is made larger.
pub fn fill((wide, high): (u32, u32), width: f32, highest: f32) -> (jint, jint) {
    let (wide, high) = (wide.max(1) as f32, high.max(1) as f32);
    let scale = (width / wide).min(highest / high);
    let side = |length: f32| ((length * scale) as jint).max(1);
    (side(wide), side(high))
}

/// What Android draws a film into.
pub fn new_film<'local>(env: &mut Env<'local>, context: &Context) -> Result<SurfaceView<'local>> {
    let view = SurfaceView::new(env, context)?;
    let number = VIEWS.get() + 1;
    VIEWS.set(number);
    let listener = WindowListener::new(env, play::FILM, number)?;
    view.get_holder(env)?.add_callback(env, &listener)?;
    Ok(view)
}

/// What is said in a film, for whoever has turned captions on for the whole phone.
pub struct Caption {
    view: Global<TextView<'static>>,
    shown: RefCell<String>,
    is_dressed: Cell<bool>,
}

impl Caption {
    pub fn new(env: &mut Env, host: &Host) -> Result<(Self, Global<TextView<'static>>)> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let view = style.text(env, context, Size::Copy, style.palette.text, &style.body)?;
        style.pad(env, view.as_ref(), 2, 1)?;
        show_if(env, view.as_ref(), false)?;
        let this = Self {
            view: env.new_global_ref(&view)?,
            shown: RefCell::default(),
            is_dressed: Cell::new(false),
        };
        Ok((this, env.new_global_ref(&view)?))
    }

    fn dress(&self, env: &mut Env, look: &Captions) -> Result<()> {
        if self.is_dressed.replace(true) {
            return Ok(());
        }
        self.view.set_text_color(env, look.ink)?;
        self.view.set_text_size(env, CAPTION * look.scale)?;
        let view: &View = self.view.as_ref();
        view.set_background_color(env, look.back)
    }

    fn show(&self, env: &mut Env, player: &Player) -> Result<()> {
        let Some(look) = &player.captions else {
            return Ok(());
        };
        let words = player.caption();
        if *self.shown.borrow() == words {
            return Ok(());
        }
        self.dress(env, look)?;
        set_text(env, &self.view, &words)?;
        show_if(env, self.view.as_ref(), !words.is_empty())?;
        self.shown.replace(words);
        Ok(())
    }
}

/// Whether the control with this number belongs to a player.
pub fn is_control(id: jint) -> bool {
    matches!(id, PLAY | SPEED | FULL)
}

impl Controls {
    /// Adds them to `column`, below the film if it is here. Otherwise `caption` is elsewhere too.
    pub fn new(
        env: &mut Env,
        host: &Host,
        (column, click): (&LinearLayout, &ButtonListener),
        kind: &Kind,
        spot: Spot<'_>,
        mut caption: Option<Caption>,
    ) -> Result<Self> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        if let Some((wide, high)) = spot.most.filter(|_| kind.is_film) {
            let shape = kind.upright().unwrap_or((16, 9));
            let (width, height) = fill(shape, wide, high);
            let film = new_film(env, context)?;
            name(env, film.as_ref(), "Film")?;
            add(env, column, &film, width, height, 0.)?;
            let (own, view) = Caption::new(env, host)?;
            add(env, column, &*view, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            caption = Some(own);
        }
        let line = SeekBar::new(env, context)?;
        name(env, line.as_ref(), "Position")?;
        // As high as a finger needs it.
        add(env, column, &line, MATCH_PARENT, style.px(48.), 0.)?;
        let ink = style.palette.text_muted;
        let time = style.text(env, context, Size::Ui, ink, &style.body)?;
        style.pad(env, time.as_ref(), 2, 0)?;
        add(env, column, &time, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let bar = LinearLayout::new(env, context)?;
        let after = spot.name.map_or_else(String::new, |own| format!(" {own}"));
        let play = style.button(env, context, PLAY, "Play", None, click)?;
        name(env, play.as_ref(), &format!("Play{after}"))?;
        let speed = style.button(env, context, SPEED, "1×", None, click)?;
        name(env, speed.as_ref(), "Speed 1×")?;
        for button in [&play, &speed] {
            add(env, &bar, button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        }
        let is_full = spot.most.is_none();
        if kind.is_film {
            let words = if is_full {
                "Leave full screen"
            } else {
                "Full screen"
            };
            let full = style.button(env, context, FULL, words, None, click)?;
            add(env, &bar, &full, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        }
        add(env, column, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            file: spot.file,
            name: after,
            is_full,
            play: env.new_global_ref(&play)?,
            speed: env.new_global_ref(&speed)?,
            line: env.new_global_ref(&line)?,
            time: env.new_global_ref(&time)?,
            caption,
            put: Cell::new(0),
            said: RefCell::default(),
        })
    }

    /// Whether the control with this number is one of these.
    pub fn click(&self, env: &mut Env, app: &Rc<App>, id: jint) -> Result<bool> {
        if !is_control(id) {
            return Ok(false);
        }
        if id == FULL {
            let (account, file) = &self.file;
            let goes = if self.is_full {
                Action::Back
            } else {
                Action::Watch(*account, file.clone())
            };
            app.act(env, &goes, &Typed::default())?;
            return Ok(true);
        }
        let Some(player) = app.playing.player() else {
            return Ok(true);
        };
        if id == SPEED {
            player.next_speed(env);
        } else if player.is_playing(env) {
            player.pause(env);
        } else if app.track().1 {
            player.play(env);
        }
        if player.is_broken() {
            app.cannot_play(env)?;
        } else {
            self.show(env, Some(&player))?;
        }
        Ok(true)
    }

    pub fn show(&self, env: &mut Env, player: Option<&Rc<Player>>) -> Result<()> {
        let play: &View = self.play.as_ref();
        let Some(player) = player else {
            // Android still looks into the file.
            return play.set_enabled(env, false);
        };
        play.set_enabled(env, true)?;
        if let Some(caption) = &self.caption {
            caption.show(env, player)?;
        }
        let at = self.follow_line(env, player)?;
        let word = if player.is_playing(env) {
            "Pause"
        } else {
            "Play"
        };
        let seconds = |milliseconds: jint| u64::from(milliseconds.unsigned_abs() / 1000);
        let (at, length) = (seconds(at), Some(seconds(player.length)));
        let now = (
            word.to_owned(),
            player.speed().to_owned(),
            clock(at, length),
        );
        let before = self.said.replace(now.clone());
        // Setting the same text again would lay out everything anew.
        if before.0 != now.0 {
            set_text(env, self.play.as_ref(), &now.0)?;
            name(env, play, &format!("{}{}", now.0, self.name))?;
        }
        if before.1 != now.1 {
            set_text(env, self.speed.as_ref(), &now.1)?;
            name(env, self.speed.as_ref(), &format!("Speed {}", now.1))?;
        }
        if before.2 != now.2 {
            set_text(env, &self.time, &now.2)?;
            name(env, self.time.as_ref(), &spoken_clock(at, length))?;
        }
        Ok(())
    }

    /// Goes where someone has moved the line, or moves it to where the player is. A finger that
    /// is still on it decides first.
    fn follow_line(&self, env: &mut Env, player: &Player) -> Result<jint> {
        let shown = self.line.get_progress(env)?;
        if self.line.is_pressed(env)? {
            return Ok(shown);
        }
        if shown != self.put.get() {
            player.seek(env, shown);
            self.put.set(shown);
            return Ok(shown);
        }
        let at = player.position(env).min(player.length);
        self.line.set_max(env, player.length)?;
        self.line.set_progress(env, at)?;
        self.put.set(at);
        Ok(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_fills_its_room_in_its_own_shape() {
        assert_eq!(fill((320, 180), 1_080., 2_000.), (1_080, 607));
        assert_eq!(fill((1_080, 1_920), 1_080., 960.), (540, 960));
        // Whatever a file says about itself.
        assert_eq!(fill((0, 0), 100., 100.), (100, 100));
        assert_eq!(fill((100_000, 1), 100., 100.), (100, 1));
    }
}
