//! A view that lies over everything and goes where a finger takes it, such as a copy of a row.

use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint},
};

use super::*;
use crate::host::Host;

// Values of `Gravity` and of `View`, and one of `android.R.id`.
const LEFT_AND_TOP: jint = 0x33;
const NO_HIDE_DESCENDANTS: jint = 4;
const CONTENT: jint = 0x0102_0002;
/// How far it seems to be above the rest.
const RAISED: f32 = 8.;

pub struct Floating {
    view: Global<View<'static>>,
    content: Global<ViewGroup<'static>>,
    /// Where the content begins in the window.
    corner: (jint, jint),
}

impl Floating {
    /// `view` has no parent yet. It takes no touch, because the finger belongs to a list by now,
    /// and a screen reader doesn't find it. Take it away with [`Self::remove`].
    pub fn new(env: &mut Env, host: &Host, view: &View, size: (jint, jint)) -> Result<Self> {
        let content = host.activity.find_view_by_id(env, CONTENT)?;
        let corner = place_of(env, &content)?;
        let content = env.cast_local::<ViewGroup>(content)?;
        view.set_elevation(env, host.style.px(RAISED) as jfloat)?;
        view.set_important_for_accessibility(env, NO_HIDE_DESCENDANTS)?;
        // Not from the right, also where everything is mirrored.
        let layout = FrameLayoutParams::new(env, size.0, size.1, LEFT_AND_TOP)?;
        content.add_view(env, view, &layout)?;
        Ok(Self {
            view: env.new_global_ref(view)?,
            content: env.new_global_ref(&content)?,
            corner,
        })
    }

    /// Its left upper corner is there now, from that of the window.
    pub fn move_to(&self, env: &mut Env, left: jfloat, top: jfloat) -> Result<()> {
        self.view
            .set_translation_x(env, left - self.corner.0 as jfloat)?;
        self.view
            .set_translation_y(env, top - self.corner.1 as jfloat)
    }

    pub fn remove(&self, env: &mut Env) -> Result<()> {
        self.content.remove_view(env, &self.view)
    }
}
