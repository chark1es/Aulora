//! The RecyclerView adapter and its scroll listener.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jboolean, jint, jlong},
};

use crate::{
    android::{MotionEvent, RowHolder, ViewGroup, ViewHolder},
    diagnostics, host,
    widgets::empty_row,
};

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
    let Some((host, shown)) = host::current(id, screen) else {
        return Ok(false);
    };
    let place = (touch.get_x(env)?, touch.get_y(env)?);
    let action = touch.get_action_masked(env)?;
    shown.touched(env, &host, action, place)
}
