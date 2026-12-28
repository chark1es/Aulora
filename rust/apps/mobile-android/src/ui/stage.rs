//! The cameras and screens of others, above the people in a call. `aulora-screens` says where each
//! stands and tells the engine which are wanted, and [`Place`] has them drawn.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use aulora_media::{
    engine::TileKey,
    video::{PlaneSink, Planes},
};
use aulora_screens::{
    calling::{Act, Shown},
    seeing::{Pose, Turned, lay_out},
};
use aulora_tokens::{Size, space};
use aulora_ui_android::{Host, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use crate::{
    android::*,
    app::App,
    canvas::{Place, Window},
    net,
};

/// The first picture's button. No screen has as many others.
const FIRST_PICTURE: jint = 200;

// Values of public constants in the Android SDK.
const GRAVITY_CENTER: jint = 0x11;
const GRAVITY_START: jint = 0x0080_0003;
const GRAVITY_TOP: jint = 0x30;

/// The pictures of one tile. The app keeps it when Android makes new views, and with it the last
/// picture.
pub struct Drawn {
    /// What the listeners of its windows call it.
    pub number: jlong,
    pub tile: TileKey,
    pub place: Place<Window>,
    turned: Arc<Turned>,
    /// How many views it has had. Android can take the window of an old one away after a new one has
    /// its own, so no two of them may have the same number.
    views: Cell<jint>,
}

impl Drawn {
    pub fn new(env: &mut Env, number: jlong, tile: TileKey) -> Result<Self> {
        let wake = net::waker(env, net::CALLS)?;
        Ok(Self {
            number,
            tile,
            place: Place::new(),
            // The view gets another size then.
            turned: Arc::new(Turned::new(move || {
                wake();
            })),
            views: Cell::new(0),
        })
    }

    fn next_view(&self) -> jint {
        self.views.set(self.views.get() + 1);
        self.views.get()
    }

    pub fn sink(&self) -> PlaneSink {
        let mut take = self.place.sink();
        let turned = Arc::clone(&self.turned);
        Box::new(move |planes: Planes<'_>| {
            take(&planes);
            turned.came(Pose::of(&planes));
        })
    }
}

struct Picture {
    id: jint,
    shown: Shown,
    drawn: Rc<Drawn>,
    frame: Global<FrameLayout<'static>>,
    surface: Global<SurfaceView<'static>>,
    name: Global<TextView<'static>>,
    /// Where the frame is, and how large the picture in it. Android lays everything out anew for
    /// each change, so there is none without need.
    area: Cell<Option<[jint; 4]>>,
    size: Cell<Option<(jint, jint)>>,
}

pub struct Stage {
    area: Global<FrameLayout<'static>>,
    click: Global<ButtonListener<'static>>,
    pictures: RefCell<Vec<Picture>>,
    next: Cell<jint>,
}

impl Stage {
    pub fn new(
        env: &mut Env,
        host: &Host,
        column: &LinearLayout,
        click: &ButtonListener,
    ) -> Result<Self> {
        let context: &Context = host.activity.as_ref();
        let area = FrameLayout::new(env, context)?;
        show_if(env, area.as_ref(), false)?;
        add(env, column, &area, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            area: env.new_global_ref(&area)?,
            click: env.new_global_ref(click)?,
            pictures: RefCell::default(),
            next: Cell::new(FIRST_PICTURE),
        })
    }

    /// What a tap on this control does, if it is one of the pictures.
    pub fn act(&self, id: jint) -> Option<Act> {
        let pictures = self.pictures.borrow();
        let found = pictures.iter().find(|picture| picture.id == id)?;
        Some(Act::Pin(found.shown.tile.clone()))
    }

    /// Everyone with a picture has a place here, and the list below has the others too. Nobody
    /// sees more at once than `tallest`, in pixels. Call it again after each layout.
    pub fn refresh(
        &self,
        env: &mut Env,
        host: &Host,
        app: &App,
        stage: &[Shown],
        tallest: jint,
    ) -> Result<()> {
        let mut old = self.pictures.take();
        let mut new = Vec::new();
        for shown in stage {
            let Some(tile) = &shown.picture else { continue };
            let known = old.iter().position(|picture| {
                picture.drawn.tile == *tile && picture.shown.tile == shown.tile
            });
            let picture = if let Some(at) = known {
                let mut picture = old.swap_remove(at);
                if picture.shown != *shown {
                    picture.shown = shown.clone();
                    picture.dress(env, &host.style)?;
                }
                picture
            } else {
                self.add(env, host, app, shown, tile)?
            };
            new.push(picture);
        }
        let group: &ViewGroup = self.area.as_ref();
        for gone in old {
            let gone: &View = gone.frame.as_ref();
            group.remove_view(env, gone)?;
        }
        show_if(env, self.area.as_ref(), !new.is_empty())?;
        self.pictures.replace(new);
        self.arrange(env, &host.style, app, tallest)
    }

    fn arrange(&self, env: &mut Env, style: &Style, app: &App, tallest: jint) -> Result<()> {
        let pictures = self.pictures.borrow();
        let view: &View = self.area.as_ref();
        let width = view.get_width(env)?;
        if !pictures.is_empty() && (width <= 0 || tallest <= 0) {
            // Android hasn't laid it out yet, and calls again. Meanwhile the engine keeps what it
            // was told before someone turned the phone.
            return Ok(());
        }
        let stage: Vec<_> = pictures.iter().map(|one| one.shown.clone()).collect();
        let (areas, _) = lay_out(&stage, style.dp(width), style.dp(tallest), space(2));
        let mut wanted = Vec::new();
        for (picture, area) in pictures.iter().zip(areas) {
            let size = (style.px(area.width), style.px(area.height));
            picture.put(env, [style.px(area.x), style.px(area.y), size.0, size.1])?;
            let size = (size.0.max(1).cast_unsigned(), size.1.max(1).cast_unsigned());
            wanted.push((picture.drawn.tile.clone(), size));
        }
        drop(pictures);
        app.see(&wanted);
        Ok(())
    }

    fn add(
        &self,
        env: &mut Env,
        host: &Host,
        app: &App,
        shown: &Shown,
        tile: &TileKey,
    ) -> Result<Picture> {
        let (style, context): (_, &Context) = (&host.style, host.activity.as_ref());
        let id = self.next.replace(self.next.get() + 1);
        let drawn = app.draws(env, tile)?;
        let frame = FrameLayout::new(env, context)?;
        let view: &View = frame.as_ref();
        view.set_id(env, id)?;
        view.set_background_color(env, argb(style.palette.surface_3))?;
        view.set_focusable(env, true)?;
        view.set_on_click_listener(env, &self.click)?;
        let feedback = style.row_feedback(env)?;
        view.set_foreground(env, &feedback)?;

        // Hidden until the first picture says how large it is. Before that it would be a hole.
        let surface = SurfaceView::new(env, context)?;
        show_if(env, surface.as_ref(), false)?;
        let listener = WindowListener::new(env, drawn.number, drawn.next_view())?;
        surface.get_holder(env)?.add_callback(env, &listener)?;
        let group: &ViewGroup = frame.as_ref();
        let layout = FrameLayoutParams::new(env, 0, 0, GRAVITY_CENTER)?;
        let child: &View = surface.as_ref();
        group.add_view(env, child, &layout)?;

        let name = style.text(env, context, Size::Ui, style.palette.text, &style.body)?;
        style.pad(env, name.as_ref(), 1, 0)?;
        name.set_max_lines(env, 1)?;
        let end = TruncateAt::end(env)?;
        name.set_ellipsize(env, &end)?;
        hide(env, &name)?;
        let layout = FrameLayoutParams::new(
            env,
            WRAP_CONTENT,
            WRAP_CONTENT,
            GRAVITY_BOTTOM | GRAVITY_START,
        )?;
        let gap = style.px(space(1));
        layout.set_margins(env, gap, gap, gap, gap)?;
        let child: &View = name.as_ref();
        group.add_view(env, child, &layout)?;

        let layout = FrameLayoutParams::new(env, 0, 0, GRAVITY_TOP | GRAVITY_START)?;
        let area: &ViewGroup = self.area.as_ref();
        area.add_view(env, view, &layout)?;
        let picture = Picture {
            id,
            shown: shown.clone(),
            drawn,
            frame: env.new_global_ref(&frame)?,
            surface: env.new_global_ref(&surface)?,
            name: env.new_global_ref(&name)?,
            area: Cell::new(None),
            size: Cell::new(None),
        };
        picture.dress(env, style)?;
        Ok(picture)
    }
}

impl Picture {
    /// Who it is, whether they speak, and what a tap does.
    fn dress(&self, env: &mut Env, style: &Style) -> Result<()> {
        let palette = &style.palette;
        // Nobody hears it from a screen reader, which would never be quiet then.
        let (ink, back) = if self.shown.is_speaking {
            (palette.on_accent, palette.accent)
        } else {
            (palette.text, palette.surface_2)
        };
        set_text(env, &self.name, &self.shown.name)?;
        self.name.set_text_color(env, argb(ink))?;
        let label: &View = self.name.as_ref();
        label.set_background_color(env, argb(back))?;
        let (words, tap) = self.shown.spoken();
        let view: &View = self.frame.as_ref();
        name(env, view, &words)?;
        describe(env, view, tap, None)
    }

    /// Puts it there, with the picture in it as large as it has to be.
    fn put(&self, env: &mut Env, area: [jint; 4]) -> Result<()> {
        let [x, y, width, height] = area;
        if self.area.replace(Some(area)) != Some(area) {
            let layout = FrameLayoutParams::new(env, width, height, GRAVITY_TOP | GRAVITY_START)?;
            layout.set_margins(env, 0, y, 0, 0)?;
            layout.set_margin_start(env, x)?;
            let view: &View = self.frame.as_ref();
            view.set_layout_params(env, &layout)?;
        }
        let Some(pose) = self.drawn.turned.take() else {
            return Ok(());
        };
        let upright = pose.rotation.upright(pose.size);
        let size = fill((width, height), upright, self.shown.is_whole());
        if self.size.replace(Some(size)) != Some(size) {
            let layout = FrameLayoutParams::new(env, size.0, size.1, GRAVITY_CENTER)?;
            let view: &View = self.surface.as_ref();
            view.set_layout_params(env, &layout)?;
            show_if(env, view, true)?;
        }
        Ok(())
    }
}

/// How large a picture is in its place. All of it can be seen if it `is_whole`. Otherwise it
/// leaves nothing empty, and the place cuts off what is too much.
fn fill(place: (jint, jint), picture: (u32, u32), is_whole: bool) -> (jint, jint) {
    let (width, height) = (place.0 as f32, place.1 as f32);
    let (wide, high) = (picture.0.max(1) as f32, picture.1.max(1) as f32);
    let (across, down) = (width / wide, height / high);
    let scale = if is_whole {
        across.min(down)
    } else {
        across.max(down)
    };
    let side = |length: f32| ((length * scale).round() as jint).max(1);
    (side(wide), side(high))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_is_there_in_full_and_a_face_leaves_nothing_empty() {
        let place = (400, 300);
        assert_eq!(fill(place, (1920, 1080), true), (400, 225));
        assert_eq!(fill(place, (1280, 720), false), (533, 300));
        // Someone who holds their phone upright.
        assert_eq!(fill(place, (360, 640), false), (400, 711));
        assert_eq!(fill(place, (360, 640), true), (169, 300));
        // Before Android has laid anything out.
        assert_eq!(fill((0, 0), (0, 0), true), (1, 1));
    }
}
