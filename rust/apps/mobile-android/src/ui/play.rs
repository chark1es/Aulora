//! The controls of a film or a sound: play, the position, and the speed. The phone's own keys
//! have the volume. A [`crate::play`] behind it goes on when the screen is built again.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use aulora_screens::files;
use aulora_tokens::Size;
use aulora_ui_android::{Host, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::FIRST_BUTTON;
use crate::{android::*, app::App, play::Player};

// Numbers of the controls, before those of the form's buttons.
const PLAY: jint = FIRST_BUTTON - 2;
const SPEED: jint = FIRST_BUTTON - 3;
/// The largest height of a film, by its width.
const TALLEST: f32 = 1.25;
/// The space beside a film, on both sides together.
const BESIDE: f32 = 32.;

pub struct Controls {
    /// Another one for each screen, so that the player finds the right surface.
    number: jlong,
    film: Option<Global<SurfaceView<'static>>>,
    play: Global<Button<'static>>,
    speed: Global<Button<'static>>,
    line: Global<SeekBar<'static>>,
    time: Global<TextView<'static>>,
    /// Where this put the line. If it is elsewhere, someone has moved it.
    put: Cell<jint>,
    said: RefCell<(String, String, String)>,
}

/// Such as 3:07, or 1:02:30.
fn clock(milliseconds: jint) -> String {
    let all = milliseconds / 1000;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Controls {
    /// Adds them to `column`. `upright` is how large a film is, and nothing for a sound.
    pub fn new(
        env: &mut Env,
        host: &Host,
        column: &LinearLayout,
        click: &ButtonListener,
        (number, is_film, upright): (jlong, bool, Option<(u32, u32)>),
    ) -> Result<Self> {
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let mut film = None;
        if is_film {
            let metrics = context.get_resources(env)?.get_display_metrics(env)?;
            let wide = (metrics.width_pixels(env)? - style.px(BESIDE)).max(1) as f32;
            let most = (metrics.height_pixels(env)? as f32 * 0.6).min(wide * TALLEST);
            let shape = upright.unwrap_or((16, 9));
            let (width, height) = files::fit(shape, wide, most, 1.);
            let view = SurfaceView::new(env, context)?;
            name(env, view.as_ref(), "Film")?;
            add(env, column, &view, width as jint, height as jint, 0.)?;
            style.gap_below(env, context, column)?;
            film = Some(env.new_global_ref(&view)?);
        }
        let line = SeekBar::new(env, context)?;
        name(env, line.as_ref(), "Position")?;
        // As high as a finger needs it.
        add(env, column, &line, MATCH_PARENT, style.px(48.), 0.)?;
        let bar = LinearLayout::new(env, context)?;
        let play = style.button(env, context, PLAY, "Play", None, click)?;
        add(env, &bar, &play, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let speed = style.button(env, context, SPEED, "1×", None, click)?;
        name(env, speed.as_ref(), "Speed 1×")?;
        add(env, &bar, &speed, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        let time = style.text(
            env,
            context,
            Size::Copy,
            style.palette.text_muted,
            &style.body,
        )?;
        style.pad(env, time.as_ref(), 2, 2)?;
        add(env, &bar, &time, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        add(env, column, &bar, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            number,
            film,
            play: env.new_global_ref(&play)?,
            speed: env.new_global_ref(&speed)?,
            line: env.new_global_ref(&line)?,
            time: env.new_global_ref(&time)?,
            put: Cell::new(0),
            said: RefCell::default(),
        })
    }

    /// Whether the control with this number is one of these.
    pub fn click(&self, env: &mut Env, app: &Rc<App>, id: jint) -> Result<bool> {
        if !matches!(id, PLAY | SPEED) {
            return Ok(false);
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
        self.show(env, Some(&player))?;
        Ok(true)
    }

    pub fn show(&self, env: &mut Env, player: Option<&Rc<Player>>) -> Result<()> {
        let play: &View = self.play.as_ref();
        let Some(player) = player else {
            // Android still looks into the file.
            return play.set_enabled(env, false);
        };
        if let Some(film) = &self.film {
            player.draw_into(env, self.number, film);
        }
        play.set_enabled(env, true)?;
        let at = self.follow_line(env, player)?;
        let word = if player.is_playing(env) {
            "Pause"
        } else {
            "Play"
        };
        let time = format!("{} / {}", clock(at), clock(player.length));
        let now = (word.to_owned(), player.speed().to_owned(), time);
        let before = self.said.replace(now.clone());
        // Setting the same text again would lay out everything anew.
        if before.0 != now.0 {
            set_text(env, self.play.as_ref(), &now.0)?;
        }
        if before.1 != now.1 {
            set_text(env, self.speed.as_ref(), &now.1)?;
            name(env, self.speed.as_ref(), &format!("Speed {}", now.1))?;
        }
        if before.2 != now.2 {
            set_text(env, &self.time, &now.2)?;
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
