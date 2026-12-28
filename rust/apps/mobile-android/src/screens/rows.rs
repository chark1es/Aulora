//! The two kinds of list row.

use aulora_tokens::Size;
use jni::{Env, errors::Result, objects::JString, refs::Reference as _, sys::jint};

use crate::{
    android::*,
    model::chat::{ConversationRow, MessageRow},
    session::Session,
    widgets::*,
};

/// Android requires a row, even from an adapter that is on its way out.
pub fn empty<'local>(env: &mut Env<'local>, parent: &ViewGroup) -> Result<View<'local>> {
    let parent: &View = parent.as_ref();
    let context = parent.get_context(env)?;
    let row = LinearLayout::new(env, &context)?;
    full_width(env, row.as_ref())?;
    Ok(row.into())
}

/// The list would shrink a row around its text otherwise.
fn full_width(env: &mut Env, row: &View) -> Result<()> {
    let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
    row.set_layout_params(env, &layout)
}

/// What the row's click and long press do, for a screen reader.
fn describe(
    env: &mut Env,
    session: &Session,
    screen: jint,
    row: &View,
    click: &str,
    hold: Option<&str>,
) -> Result<()> {
    let click = env.new_string(click)?;
    let hold = match hold {
        Some(hold) => env.new_string(hold)?,
        None => JString::null(),
    };
    let labels = Labels::new(env, session.id, screen, &click, &hold)?;
    row.set_accessibility_delegate(env, &labels)
}

/// Only the row takes touches and focus, and a screen reader reads it as one item.
fn hide(env: &mut Env, text: &TextView) -> Result<()> {
    let text: &View = text.as_ref();
    text.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)
}

pub fn new_conversation<'local>(
    env: &mut Env<'local>,
    session: &Session,
    screen: jint,
    id: jint,
) -> Result<View<'local>> {
    let style = &session.style;
    let context: &Context = session.activity.as_ref();
    let row = LinearLayout::new(env, context)?;
    row.set_orientation(env, VERTICAL)?;
    let view: &View = row.as_ref();
    full_width(env, view)?;
    style.pad(env, view, 4, 2)?;
    view.set_minimum_height(env, style.px(TARGET))?;
    let palette = style.palette;
    let title = style.text(env, context, Size::Copy, palette.text, &style.strong)?;
    let preview = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
    preview.set_single_line(env, true)?;
    let end = TruncateAt::end(env)?;
    preview.set_ellipsize(env, &end)?;
    for text in [&title, &preview] {
        hide(env, text)?;
        add(env, &row, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    view.set_id(env, id)?;
    let click = ButtonListener::new(env, session.id, screen)?;
    view.set_on_click_listener(env, &click)?;
    describe(env, session, screen, view, "Open", None)?;
    let touch = style.row_feedback(env)?;
    view.set_foreground(env, &touch)?;
    Ok(row.into())
}

pub fn fill_conversation(env: &mut Env, row: &View, content: &ConversationRow) -> Result<()> {
    let texts = env.new_cast_local_ref::<ViewGroup>(row)?;
    put(env, &texts, 0, content.title)?;
    put(env, &texts, 1, &content.preview)?;
    let spoken = format!("{}: {}", content.title, content.preview);
    name(env, row, &spoken)
}

/// A message, with an Edit button that only some rows show.
pub fn new_message<'local>(
    env: &mut Env<'local>,
    session: &Session,
    screen: jint,
    id: jint,
    edit_id: jint,
) -> Result<View<'local>> {
    let style = &session.style;
    let palette = style.palette;
    let context: &Context = session.activity.as_ref();
    let row = LinearLayout::new(env, context)?;
    let view: &View = row.as_ref();
    full_width(env, view)?;
    style.pad(env, view, 4, 2)?;
    view.set_minimum_height(env, style.px(TARGET))?;
    let author = style.text(env, context, Size::Ui, palette.accent_text, &style.strong)?;
    let body = style.text(env, context, Size::Copy, palette.text, &style.body)?;
    let texts = LinearLayout::new(env, context)?;
    texts.set_orientation(env, VERTICAL)?;
    for text in [&author, &body] {
        hide(env, text)?;
        add(env, &texts, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    add(env, &row, &texts, 0, WRAP_CONTENT, 1.)?;

    view.set_id(env, id)?;
    let click = ButtonListener::new(env, session.id, screen)?;
    view.set_on_click_listener(env, &click)?;
    let copy = CopyListener::new(env, session.id, screen)?;
    view.set_on_long_click_listener(env, &copy)?;
    describe(env, session, screen, view, "Reply", Some("Copy message"))?;
    // In front, because the background marks the search result.
    let touch = style.row_feedback(env)?;
    view.set_foreground(env, &touch)?;

    let edit = style.button(env, context, edit_id, "Edit", None, &click)?;
    let text: &TextView = edit.as_ref();
    // The theme would reserve 88 dp of the message's width.
    text.set_min_width(env, style.px(TARGET))?;
    name(env, edit.as_ref(), "Edit message")?;
    add(env, &row, &edit, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
    Ok(row.into())
}

pub fn fill_message(env: &mut Env, style: &Style, row: &View, content: &MessageRow) -> Result<()> {
    let parts = env.new_cast_local_ref::<ViewGroup>(row)?;
    let texts = parts.get_child_at(env, 0)?;
    let texts = env.cast_local::<ViewGroup>(texts)?;
    put(env, &texts, 0, content.author)?;
    put(env, &texts, 1, &content.body)?;
    let label = if content.found { "Search result. " } else { "" };
    let spoken = format!("{label}{}: {}", content.author, content.body);
    name(env, row, &spoken)?;
    // Both every time, because a recycled row may have shown another message.
    let edit = parts.get_child_at(env, 1)?;
    show_if(env, &edit, content.editable)?;
    if content.found {
        let border = Some((1., style.palette.accent_text));
        let mark = style.rounded(env, argb(style.palette.accent_soft), border)?;
        row.set_background(env, &mark)
    } else {
        row.set_background(env, Drawable::null())
    }
}

fn put(env: &mut Env, row: &ViewGroup, child: jint, text: &str) -> Result<()> {
    let view = row.get_child_at(env, child)?;
    let view = env.cast_local::<TextView>(view)?;
    set_text(env, &view, text)
}
