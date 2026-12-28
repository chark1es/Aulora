//! The RecyclerView adapter and its scroll listener.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jint, jlong},
};

use crate::{
    android::{RowHolder, ViewGroup, ViewHolder},
    diagnostics, screens, session,
};

pub fn get_item_count<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<jint> {
    Ok(session::current(id, screen).map_or(0, |(session, shown)| shown.rows(&session) as jint))
}

pub fn get_item_id<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    position: jint,
) -> Result<jlong> {
    Ok(session::current(id, screen).map_or(-1, |(session, shown)| {
        shown.row_id(&session, position as usize)
    }))
}

pub fn on_create_view_holder<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    parent: ViewGroup<'local>,
) -> Result<RowHolder<'local>> {
    let row = match session::current(id, screen) {
        Some((session, shown)) => {
            diagnostics::count(|counts| &counts.rows_made);
            shown.new_row(env, &session, &parent)?
        }
        None => screens::empty_row(env, &parent)?,
    };
    screens::holder(env, id, screen, &row)
}

pub fn on_bind_view_holder<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
    holder: RowHolder<'local>,
    position: jint,
) -> Result<()> {
    let Some((session, shown)) = session::current(id, screen) else {
        return Ok(());
    };
    diagnostics::count(|counts| &counts.rows_bound);
    let holder: &ViewHolder = holder.as_ref();
    let row = holder.item_view(env)?;
    shown.fill_row(env, &session, &row, position as usize)
}

pub fn on_view_recycled<'local>(
    _: &mut Env<'local>,
    _: JClass<'local>,
    id: jlong,
    screen: jint,
) -> Result<()> {
    if session::current(id, screen).is_some() {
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
    let Some((_, shown)) = session::current(id, screen) else {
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
    match session::current(id, screen) {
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
    match session::current(id, screen) {
        Some((session, shown)) => shown.scrolled(env, &session),
        None => Ok(()),
    }
}
