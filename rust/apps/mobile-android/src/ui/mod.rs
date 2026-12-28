//! The kinds of screen that draw what `aulora-screens` describes: a form, a list, the messages
//! of a conversation, all emojis, texts that stay, a board, and a calendar.

mod avatar;
pub mod call;
mod day;
mod emoji;
mod film;
mod form;
mod guard;
mod list;
mod message;
mod page;
mod paper;
mod parts;
mod play;
mod ring;
mod row;
mod stage;
mod talk;
mod touches;
mod wall;

use std::rc::Rc;

use aulora_screens::view;
use aulora_tokens::Size;
use aulora_ui_android::{Host, Screen, widgets::*};
use jni::{Env, errors::Result, sys::jint};

use crate::{android::*, app::App};

/// The first of a screen's buttons. The others follow in their order.
const FIRST_BUTTON: jint = 100;

const CLIPBOARD_SERVICE: &str = "clipboard";

pub use guard::Guard;
pub use paper::At;
pub use ring::{Card, spoken as ringing_spoken};
pub use stage::Drawn;

/// Replaces what the activity shows. `is_small` if it is the small window over other apps.
pub fn show(
    env: &mut Env,
    host: &Host,
    app: &Rc<App>,
    view: &view::View,
    is_small: bool,
) -> Result<()> {
    host.show(env, |env, number| {
        let app = app.clone();
        let screen: Rc<dyn Screen> = if let Some(room) = &view.shape.room {
            Rc::new(talk::Talk::new(env, host, app, view, room, number)?)
        } else if let Some((account, board)) = &view.shape.wall {
            Rc::new(wall::Wall::new(
                env,
                host,
                app,
                view,
                (*account, board),
                number,
            )?)
        } else if let Some(first) = &view.shape.day {
            Rc::new(day::Day::new(env, host, app, view, first, number)?)
        } else if view.shape.call {
            Rc::new(call::CallScreen::new(
                env,
                host,
                app,
                view,
                (number, is_small),
            )?)
        } else if view.shape.emojis {
            Rc::new(emoji::Emojis::new(env, host, app, view, number)?)
        } else if view.shape.paper.is_some() {
            Rc::new(paper::PaperScreen::new(env, host, app, view, number)?)
        } else if view.shape.is_list {
            Rc::new(list::Rows::new(env, host, app, view, number)?)
        } else if view.shape.is_film
            && let Some(film) = film::Film::new(env, host, app.clone(), view, number)?
        {
            Rc::new(film)
        } else {
            Rc::new(form::Form::new(env, host, app, view, number)?)
        };
        Ok(screen)
    })?;
    film::turn(env, &host.activity, app, &view.shape)
}

/// Whether the open screen can go on with this shape. Buttons change in their place, because
/// someone may be writing.
pub fn is_same(old: &view::Shape, new: &view::Shape) -> bool {
    old == new
        || *old
            == view::Shape {
                buttons: old.buttons.clone(),
                ..new.clone()
            }
}

/// Android can refuse, such as while the app isn't in front. `is_secret` keeps what is copied
/// out of the preview that Android shows of it.
pub fn set_clipboard(env: &mut Env, context: &Context, text: &str, is_secret: bool) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_stays_when_only_its_buttons_change() {
        let old = view::Shape {
            title: "general".into(),
            buttons: vec![view::Button::other(view::Action::Retry, "Call")],
            ..view::Shape::default()
        };
        let mut new = old.clone();
        new.buttons[0].label = "Join call".into();
        assert!(is_same(&old, &new));
        new.title = "maps".into();
        assert!(!is_same(&old, &new));
    }
}
