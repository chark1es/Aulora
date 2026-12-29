//! A film that takes the whole window. A tap on it shows the controls or hides them, and the
//! system's bars go with them. The player behind it is the one of the row or the page that
//! someone came from.

use std::{cell::Cell, rc::Rc};

use aulora_media_kind::Kind;
use aulora_screens::view::{self, Action, Typed};
use aulora_tokens::space;
use aulora_ui_android::{Base, Host, Screen, older, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::play::{Caption, Controls, Spot, fill, new_film};
use crate::{android::*, app::App};

const FILM: jint = 100;
const BLACK: jint = 0xff00_0000_u32.cast_signed();

// Values of public constants in the Android SDK.
const GRAVITY_CENTER: jint = 0x11;
const GRAVITY_BOTTOM_CENTER: jint = 0x51;
const SCREEN_ORIENTATION_UNSPECIFIED: jint = -1;
const SCREEN_ORIENTATION_SENSOR_LANDSCAPE: jint = 6;
const ACCESSIBILITY_SERVICE: &str = "accessibility";

pub struct Film {
    app: Rc<App>,
    base: Base,
    kind: Kind,
    header: Global<LinearLayout<'static>>,
    area: Global<FrameLayout<'static>>,
    film: Global<SurfaceView<'static>>,
    /// The controls with what is around them.
    below: Global<LinearLayout<'static>>,
    controls: Controls,
    /// Whether only the film is there, once that is decided.
    is_bare: Cell<Option<bool>>,
    size: Cell<(jint, jint)>,
    layout: Global<LayoutListener<'static>>,
    /// Behind the controls.
    ground: jint,
}

/// Turns the phone for a film that is wider than high, also if someone has locked it upright. Any
/// other screen is as the phone is held.
pub fn turn(env: &mut Env, activity: &Activity, app: &App, shape: &view::Shape) -> Result<()> {
    let film = app.track().0.filter(|_| shape.is_film);
    let is_wide = film.is_some_and(|track| {
        let upright = track.kind.upright();
        upright.is_none_or(|(wide, high)| wide > high)
    });
    activity.set_requested_orientation(
        env,
        if is_wide {
            SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        } else {
            SCREEN_ORIENTATION_UNSPECIFIED
        },
    )
}

/// Whether somebody hears the screen instead of seeing it.
fn is_read_out(env: &mut Env, context: &Context) -> Result<bool> {
    let name = env.new_string(ACCESSIBILITY_SERVICE)?;
    let manager = context.get_system_service(env, &name)?;
    let manager = env.cast_local::<AccessibilityManager>(manager)?;
    manager.is_touch_exploration_enabled(env)
}

impl Film {
    /// Nothing if nothing plays any more.
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        number: jint,
    ) -> Result<Option<Self>> {
        let track = app.track().0;
        let (Some(track), Some(file)) = (track, view.shape.plays.clone()) else {
            return Ok(None);
        };
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let heading = Heading {
            title: &view.shape.title,
            note: None,
            goes_back: true,
        };
        let frame = Frame::new(env, host, number, &heading, style.palette.bg)?;
        let area = FrameLayout::new(env, context)?;
        add(env, &frame.root, &area, MATCH_PARENT, 0, 1.)?;
        let film = new_film(env, context)?;
        let own: &View = film.as_ref();
        own.set_id(env, FILM)?;
        own.set_on_click_listener(env, &frame.click)?;
        name(env, own, "Film")?;
        let group: &ViewGroup = area.as_ref();
        let layout = FrameLayoutParams::new(env, 1, 1, GRAVITY_CENTER)?;
        group.add_view(env, own, &layout)?;
        let (caption, words) = Caption::new(env, host)?;
        let layout =
            FrameLayoutParams::new(env, WRAP_CONTENT, WRAP_CONTENT, GRAVITY_BOTTOM_CENTER)?;
        let gap = style.px(space(4));
        layout.set_margins(env, gap, gap, gap, gap)?;
        let child: &View = (*words).as_ref();
        group.add_view(env, child, &layout)?;

        let below = LinearLayout::new(env, context)?;
        below.set_orientation(env, VERTICAL)?;
        style.pad(env, below.as_ref(), 4, 1)?;
        let spot = Spot {
            file,
            name: None,
            most: None,
        };
        let place = (&below, &frame.click);
        let controls = Controls::new(env, host, place, &track.kind, spot, Some(caption))?;
        add(env, &frame.root, &below, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let listener = LayoutListener::new(env, host.id, number)?;
        let root: &View = frame.root.as_ref();
        root.get_view_tree_observer(env)?
            .add_on_global_layout_listener(env, &listener)?;
        Ok(Some(Self {
            app,
            kind: track.kind,
            header: env.new_global_ref(&frame.header)?,
            area: env.new_global_ref(&area)?,
            film: env.new_global_ref(&film)?,
            below: env.new_global_ref(&below)?,
            controls,
            is_bare: Cell::new(None),
            size: Cell::new((0, 0)),
            layout: env.new_global_ref(&listener)?,
            ground: argb(style.palette.bg),
            base: Base::new(env, frame)?,
        }))
    }

    fn set_bare(&self, env: &mut Env, host: &Host, bare: bool) -> Result<()> {
        if self.is_bare.replace(Some(bare)) == Some(bare) {
            return Ok(());
        }
        show_if(env, self.header.as_ref(), !bare)?;
        show_if(env, self.below.as_ref(), !bare)?;
        let ground = if bare { BLACK } else { self.ground };
        self.base.root.set_background_color(env, ground)?;
        let tap = if bare {
            "Show the controls"
        } else {
            "Hide the controls"
        };
        describe(env, self.film.as_ref(), tap, None)?;
        let window = host.activity.get_window(env)?;
        older::hide_bars(env, &window, bare)
    }
}

impl Screen for Film {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        // Whoever can't see the film has to find what it is controlled with.
        let is_read_out = is_read_out(env, host.activity.as_ref())?;
        self.set_bare(env, host, !is_read_out)?;
        self.refresh(env, host)
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        let window = host.activity.get_window(env)?;
        older::hide_bars(env, &window, false)?;
        self.base
            .root
            .get_view_tree_observer(env)?
            .remove_on_global_layout_listener(env, &self.layout)?;
        self.base.close(env, host)
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, host: &Host, id: jint, _: &View) -> Result<()> {
        if id == FILM {
            return self.set_bare(env, host, self.is_bare.get() == Some(false));
        }
        self.controls.click(env, &self.app, id).map(drop)
    }

    /// As large as there is room, in its own shape.
    fn laid_out(&self, env: &mut Env, _: &Host) -> Result<()> {
        let area: &View = self.area.as_ref();
        let (wide, high) = (area.get_width(env)?, area.get_height(env)?);
        if wide <= 0 || high <= 0 {
            return Ok(());
        }
        let shape = self.kind.upright().unwrap_or((16, 9));
        let size = fill(shape, wide as f32, high as f32);
        // Each change is another layout.
        if self.size.replace(size) == size {
            return Ok(());
        }
        let layout = FrameLayoutParams::new(env, size.0, size.1, GRAVITY_CENTER)?;
        let film: &View = self.film.as_ref();
        film.set_layout_params(env, &layout)
    }

    fn refresh(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.controls.show(env, self.app.playing.player().as_ref())
    }
}
