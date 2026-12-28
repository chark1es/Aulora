//! The kinds of screen that draw what `aulora-screens` describes: a form, a list, and the
//! messages of a conversation.

mod emoji;
mod form;
mod list;
mod talk;

use std::rc::Rc;

use aulora_screens::view;
use aulora_tokens::Size;
use aulora_ui_android::{Host, Screen, widgets::*};
use jni::{Env, errors::Result, sys::jint};

use crate::{android::*, app::App};

/// The first of a screen's buttons. The others follow in their order.
const FIRST_BUTTON: jint = 100;

const CLIPBOARD_SERVICE: &str = "clipboard";

/// Replaces what the activity shows.
pub fn show(env: &mut Env, host: &Host, app: &Rc<App>, view: &view::View) -> Result<()> {
    let app = app.clone();
    host.show(env, |env, number| {
        let screen: Rc<dyn Screen> = if let Some(room) = &view.shape.room {
            Rc::new(talk::Talk::new(env, host, app, view, room, number)?)
        } else if view.shape.emojis {
            Rc::new(emoji::Emojis::new(env, host, app, view, number)?)
        } else if view.shape.is_list {
            Rc::new(list::Rows::new(env, host, app, view, number)?)
        } else {
            Rc::new(form::Form::new(env, host, app, view, number)?)
        };
        Ok(screen)
    })
}

/// Android can refuse, such as while the app isn't in front. `is_secret` keeps what is copied
/// out of the preview that Android shows of it.
pub fn set_clipboard(
    env: &mut Env,
    context: &Context,
    text: &str,
    is_secret: bool,
) -> Result<()> {
    // The value of `ClipDescription.EXTRA_IS_SENSITIVE`. Before Android 13, nothing reads it.
    const SENSITIVE: &str = "android.content.extra.IS_SENSITIVE";
    let name = env.new_string(CLIPBOARD_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    let clipboard = env.cast_local::<ClipboardManager>(service)?;
    let label = env.new_string("Message")?;
    let text = env.new_string(text)?;
    let clip = ClipData::new_plain_text(env, &label, &text)?;
    if is_secret {
        let extras = PersistableBundle::new(env)?;
        let name = env.new_string(SENSITIVE)?;
        extras.put_boolean(env, &name, true)?;
        clip.get_description(env)?.set_extras(env, &extras)?;
    }
    clipboard.set_primary_clip(env, &clip)
}

/// A time as the phone writes it. `flags` are values of `DateUtils.FORMAT_*`.
fn written(env: &mut Env, host: &Host, at: i64, flags: jint) -> Result<String> {
    let context: &Context = host.activity.as_ref();
    DateUtils::format_date_time(env, context, at, flags)?.try_to_string(env)
}

/// The buttons of a screen, in `bar`. Each has the next number.
fn add_buttons<'local>(
    env: &mut Env<'local>,
    host: &Host,
    bar: &LinearLayout,
    click: &ButtonListener,
    buttons: &[view::Button],
) -> Result<Vec<Button<'local>>> {
    let context: &Context = host.activity.as_ref();
    let mut added = Vec::new();
    for (id, button) in (FIRST_BUTTON..).zip(buttons) {
        let fill = button.main.then_some(host.style.palette.accent);
        let built = host
            .style
            .button(env, context, id, &button.label, fill, click)?;
        add(env, bar, &built, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        added.push(built);
    }
    Ok(added)
}

/// Says what is happening. It takes no room while there is nothing to say.
fn status_line<'local>(env: &mut Env<'local>, host: &Host) -> Result<TextView<'local>> {
    let style = &host.style;
    let context: &Context = host.activity.as_ref();
    let line = style.text(
        env,
        context,
        Size::Copy,
        style.palette.accent_text,
        &style.body,
    )?;
    announce_changes(env, line.as_ref())?;
    show_if(env, line.as_ref(), false)?;
    Ok(line)
}

fn say_status(env: &mut Env, line: &TextView, status: Option<&str>) -> Result<()> {
    if let Some(status) = status {
        set_text(env, line, status)?;
    }
    show_if(env, line.as_ref(), status.is_some())
}
