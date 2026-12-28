//! The keyboard, whose connection to the app the checks type through. It has no
//! keys, only a gray panel, so that screenshots show where it is.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use jni::{Env, errors::Result, objects::JClass, refs::Global, sys::jint, sys::jlong};

use crate::android::{
    Context, DisplayMetrics, InputMethodService, KeyboardInsets, LinearLayout, LinearLayoutParams,
    ScriptedKeyboard, TextView, View, ViewGroup,
};

pub struct Keyboard {
    id: jlong,
    pub service: Global<InputMethodService<'static>>,
}

pub static KEYBOARD: Mutex<Option<Keyboard>> = Mutex::new(None);

/// Claims the whole screen for a small panel at the bottom, as a keyboard that
/// floats or draws over the app can.
pub static ABSURD: AtomicBool = AtomicBool::new(false);

/// About as tall as ordinary keyboards are, in dp. Android adds a strip of 48 dp
/// below.
const PORTRAIT: f32 = 280.;
const LANDSCAPE: f32 = 160.;
/// The panel, when the claim is absurd.
const SMALL: f32 = 60.;

const GRAVITY_CENTER: jint = 0x11;
const GRAVITY_BOTTOM: jint = 0x50;
const MATCH_PARENT: jint = -1;
const WRAP_CONTENT: jint = -2;
const GRAY: jint = 0xff9e_9e9e_u32.cast_signed();
const BLACK: jint = 0xff00_0000_u32.cast_signed();

fn metrics<'local>(
    env: &mut Env<'local>,
    service: &InputMethodService,
) -> Result<DisplayMetrics<'local>> {
    let context: &Context = service.as_ref();
    context.get_resources(env)?.get_display_metrics(env)
}

/// Android asks again after a rotation.
pub fn on_create_input_view<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    keyboard: ScriptedKeyboard<'local>,
) -> Result<View<'local>> {
    let service: &InputMethodService = keyboard.as_ref();
    let kept = env.new_global_ref(service)?;
    *KEYBOARD.lock().unwrap() = Some(Keyboard { id, service: kept });

    let metrics = metrics(env, service)?;
    let (width, height) = (metrics.width_pixels(env)?, metrics.height_pixels(env)?);
    let density = metrics.density(env)?;
    let absurd = ABSURD.load(Relaxed);
    let panel = match absurd {
        true => SMALL,
        false if width > height => LANDSCAPE,
        false => PORTRAIT,
    };
    let panel = (panel * density) as jint;

    let context: &Context = service.as_ref();
    let label = TextView::new(env, context)?;
    let text = env.new_string("Scripted keyboard")?;
    label.set_text(env, &text)?;
    label.set_text_color(env, BLACK)?;
    label.set_gravity(env, GRAVITY_CENTER)?;
    let view: &View = label.as_ref();
    view.set_background_color(env, GRAY)?;
    view.set_minimum_height(env, panel)?;

    // A layout keeps to its minimum height. A plain view takes all there is.
    let root = LinearLayout::new(env, context)?;
    root.set_gravity(env, GRAVITY_BOTTOM)?;
    let outer: &View = root.as_ref();
    outer.set_minimum_height(env, if absurd { height } else { panel })?;
    let group: &ViewGroup = root.as_ref();
    let layout = LinearLayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
    group.add_view(env, view, &layout)?;
    Ok(root.into())
}

/// Android has worked out what the keyboard covers. The absurd one claims all of
/// its window, and leaves the upper half to the app's touches.
pub fn on_compute_insets<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    keyboard: ScriptedKeyboard<'local>,
    insets: KeyboardInsets<'local>,
) -> Result<()> {
    const TOUCHABLE_INSETS_REGION: jint = 3;
    if !ABSURD.load(Relaxed) {
        return Ok(());
    }
    let service: &InputMethodService = keyboard.as_ref();
    let metrics = metrics(env, service)?;
    let (width, height) = (metrics.width_pixels(env)?, metrics.height_pixels(env)?);
    insets.set_content_top_insets(env, 0)?;
    insets.set_visible_top_insets(env, 0)?;
    insets.set_touchable_insets(env, TOUCHABLE_INSETS_REGION)?;
    let region = insets.touchable_region(env)?;
    region.set(env, 0, height / 2, width, height * 2)?;
    Ok(())
}

pub fn on_destroy<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    _: ScriptedKeyboard<'local>,
) -> Result<()> {
    // The next one may have started already.
    let ended = {
        let mut keyboard = KEYBOARD.lock().unwrap();
        keyboard.take_if(|keyboard| keyboard.id == id)
    };
    drop(ended);
    Ok(())
}
