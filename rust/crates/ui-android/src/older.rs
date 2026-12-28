//! The one place for what screens need and older versions of Android do in another way.
//! Back is the exception: see [`crate::widgets::Back`].
//!
//! To support a version that is older still, lower `min_api` in the app's `ndk.sh`, mark
//! what `check-api.py` then names, and give each of those another way here.

use jni::{Env, errors::Result, refs::Reference as _, sys::jint};

use crate::{
    android::*,
    insets::Edges,
    widgets::{name, set_state},
};

/// Lets the app draw behind the system's bars, and make room for them itself.
pub fn use_whole_window(env: &mut Env, window: &Window) -> Result<()> {
    if since(30) {
        return window.set_decor_fits_system_windows(env, false);
    }
    // Values of `View.SYSTEM_UI_FLAG_LAYOUT_*`: stable, behind the navigation bar, and
    // behind the status bar.
    const WHOLE: jint = 0x100 | 0x200 | 0x400;
    let decor = window.get_decor_view(env)?;
    // The theme has put its own flags there, such as for dark icons.
    let flags = decor.get_system_ui_visibility(env)?;
    decor.set_system_ui_visibility(env, flags | WHOLE)
}

/// Leaves the whole window to the app, such as for a film, or shows the system's bars again.
/// Someone who swipes from an edge sees them for a moment.
pub fn hide_bars(env: &mut Env, window: &Window, hidden: bool) -> Result<()> {
    if since(30) {
        // Values of `WindowInsets.Type`: the status and the navigation bar.
        const BARS: jint = 0x1 | 0x2;
        const SHOW_FOR_A_MOMENT: jint = 2;
        // It makes the window's content if there is none yet, as while a screen is created anew.
        // Android would end the app over the next call otherwise.
        window.get_decor_view(env)?;
        let bars = window.get_insets_controller(env)?;
        if bars.is_null() {
            return Ok(());
        }
        if hidden {
            bars.set_system_bars_behavior(env, SHOW_FOR_A_MOMENT)?;
            return bars.hide(env, BARS);
        }
        return bars.show(env, BARS);
    }
    // Values of `View.SYSTEM_UI_FLAG_*`: no navigation bar, no status bar, and both come back
    // for a moment.
    const HIDDEN: jint = 0x2 | 0x4 | 0x1000;
    let decor = window.get_decor_view(env)?;
    let flags = decor.get_system_ui_visibility(env)?;
    let flags = if hidden {
        flags | HIDDEN
    } else {
        flags & !HIDDEN
    };
    decor.set_system_ui_visibility(env, flags)
}

/// What the bars and the cutout take, and how much the keyboard does at the bottom.
pub fn edges(env: &mut Env, insets: &WindowInsets) -> Result<(Edges, jint)> {
    if since(30) {
        // Values of `WindowInsets.Type`: status, navigation and caption bars, the
        // keyboard, and the cutout.
        const BARS: jint = 0x1 | 0x2 | 0x4 | 0x80;
        const KEYBOARD: jint = 0x8;
        let bars = insets.get_insets(env, BARS)?;
        let bars = Edges {
            left: bars.left(env)?,
            top: bars.top(env)?,
            right: bars.right(env)?,
            bottom: bars.bottom(env)?,
        };
        let keyboard = insets.get_insets(env, KEYBOARD)?.bottom(env)?;
        return Ok((bars, keyboard));
    }
    let all = Edges {
        left: insets.get_system_window_inset_left(env)?,
        top: insets.get_system_window_inset_top(env)?,
        right: insets.get_system_window_inset_right(env)?,
        bottom: insets.get_system_window_inset_bottom(env)?,
    };
    Ok(crate::insets::apart(
        all,
        insets.get_stable_inset_bottom(env)?,
    ))
}

/// What a view answers once it has made room for all of them.
pub fn consumed<'local>(
    env: &mut Env<'local>,
    insets: &WindowInsets,
) -> Result<WindowInsets<'local>> {
    if since(30) {
        WindowInsets::consumed(env)
    } else {
        insets.consume_system_window_insets(env)
    }
}

pub fn window_height(env: &mut Env, activity: &Activity) -> Result<jint> {
    if since(30) {
        return activity
            .get_window_manager(env)?
            .get_current_window_metrics(env)?
            .get_bounds(env)?
            .height(env);
    }
    let height = activity
        .get_window(env)?
        .get_decor_view(env)?
        .get_height(env)?;
    if height > 0 {
        return Ok(height);
    }
    // Before the first layout. This leaves out the navigation bar.
    let context: &Context = activity.as_ref();
    context
        .get_resources(env)?
        .get_display_metrics(env)?
        .height_pixels(env)
}

/// Has a screen reader say what `view` is, and the state that it is in.
pub fn name_with_state(env: &mut Env, view: &View, label: &str, state: &str) -> Result<()> {
    if since(30) {
        name(env, view, label)?;
        set_state(env, view, state)
    } else {
        name(env, view, &format!("{label}, {state}"))
    }
}
