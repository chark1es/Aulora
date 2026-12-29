//! The RecyclerView adapter and its listeners, and a page that scrolls.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jboolean, jint, jlong},
};

use crate::{
    android::{MotionEvent, RowHolder, ViewGroup, ViewHolder},
    diagnostics, host,
    screen::Goes,
    widgets::empty_row,
};

/// Marks a touch that isn't for a link. Android has this field for the edges of a screen that a
/// finger touches, leaves it empty, and keeps it with the touch on its way through the views.
const PAST_LINKS: jint = 0x4000_0000;

pub fn get_item_count<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<jint> {
    Ok(host::current(id, screen).map_or(0, |(_, shown)| shown.rows() as jint))
}

pub fn get_item_id<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    position: jint,
) -> Result<jlong> {
    Ok(host::current(id, screen).map_or(-1, |(_, shown)| shown.row_id(position as usize)))
}

pub fn on_create_view_holder<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    parent: ViewGroup<'local>,
) -> Result<RowHolder<'local>> {
    let row = match host::current(id, screen) {
        Some((host, shown)) => {
            diagnostics::count(|counts| &counts.rows_made);
            shown.new_row(env, &host, &parent)?
        }
        None => empty_row(env, &parent)?,
    };
    RowHolder::new(env, &row)
}

pub fn on_bind_view_holder<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    holder: RowHolder<'local>,
    position: jint,
) -> Result<()> {
    let Some((host, shown)) = host::current(id, screen) else {
        return Ok(());
    };
    diagnostics::count(|counts| &counts.rows_bound);
    let holder: &ViewHolder = holder.as_ref();
    let row = holder.item_view(env)?;
    shown.fill_row(env, &host, &row, position as usize)
}

pub fn on_view_recycled<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    if host::current(id, screen).is_some() {
        diagnostics::count(|counts| &counts.rows_recycled);
    }
    Ok(())
}

/// Runs just before the row leaves, while it can still have the focus.
pub fn on_view_detached_from_window<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    holder: RowHolder<'local>,
) -> Result<()> {
    let Some((_, shown)) = host::current(id, screen) else {
        return Ok(());
    };
    let holder: &ViewHolder = holder.as_ref();
    let row = holder.item_view(env)?;
    let row_id = holder.get_item_id(env)?;
    shown.row_leaves(env, row_id, &row)
}

pub fn on_scroll_state_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    state: jint,
) -> Result<()> {
    match host::current(id, screen) {
        Some((_, shown)) => shown.scroll_state(env, state),
        None => Ok(()),
    }
}

pub fn on_scrolled<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    match host::current(id, screen) {
        Some((_, shown)) => shown.scrolled(env),
        None => Ok(()),
    }
}

pub fn on_intercept_touch_event<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    touch: MotionEvent<'local>,
) -> Result<jboolean> {
    pass_on(env, (id, screen), &touch).map(|goes| goes == Goes::Nowhere)
}

/// The rest of a touch that the screen has taken.
pub fn on_touch_event<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    touch: MotionEvent<'local>,
) -> Result<()> {
    let Some((host, shown)) = host::current(id, screen) else {
        return Ok(());
    };
    let place = (touch.get_x(env)?, touch.get_y(env)?);
    let action = touch.get_action_masked(env)?;
    shown.follows(env, &host, action, place)
}

pub fn dispatch_touch_event<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    touch: MotionEvent<'local>,
) -> Result<()> {
    pass_on(env, (id, screen), &touch).map(drop)
}

/// The wheel of a mouse, and whatever else isn't a finger.
pub fn on_generic_motion_event<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    touch: MotionEvent<'local>,
) -> Result<()> {
    pass_on(env, (id, screen), &touch).map(drop)
}

pub fn on_scroll_changed<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    top: jint,
    old_top: jint,
) -> Result<()> {
    match host::current(id, screen) {
        Some((_, shown)) => shown.page_scrolled(env, old_top - top),
        None => Ok(()),
    }
}

/// Has the screen see a touch before its rows do.
fn pass_on(env: &mut Env, (id, screen): (jlong, jint), touch: &MotionEvent) -> Result<Goes> {
    let Some((host, shown)) = host::current(id, screen) else {
        return Ok(Goes::ToRows);
    };
    let place = (touch.get_x(env)?, touch.get_y(env)?);
    let action = touch.get_action_masked(env)?;
    let goes = shown.touched(env, &host, action, place)?;
    if goes == Goes::PastLinks {
        // The same touch goes on to the text, which looks for it. See `MessageText`.
        touch.set_edge_flags(env, PAST_LINKS)?;
    }
    Ok(goes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_looks_for_the_same_mark() {
        let java = include_str!("../../../bridge-generator/src/ui.rs");
        let looks = format!("(event.getEdgeFlags() & {PAST_LINKS:#x}) != 0");
        assert!(java.contains(&looks), "{looks}");
    }
}
