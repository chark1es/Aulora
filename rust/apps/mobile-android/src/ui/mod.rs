//! The two kinds of screen that draw what `aulora-screens` describes: a form and a list.

mod form;
mod list;

use std::rc::Rc;

use aulora_screens::view;
use aulora_tokens::Size;
use aulora_ui_android::{Host, Screen, widgets::*};
use jni::{Env, errors::Result, sys::jint};

use crate::{android::*, app::App};

/// The first of a screen's buttons. The others follow in their order.
const FIRST_BUTTON: jint = 100;

/// Replaces what the activity shows.
pub fn show(env: &mut Env, host: &Host, app: &Rc<App>, view: &view::View) -> Result<()> {
    let app = app.clone();
    host.show(env, |env, number| {
        let screen: Rc<dyn Screen> = if view.shape.is_list {
            Rc::new(list::Rows::new(env, host, app, view, number)?)
        } else {
            Rc::new(form::Form::new(env, host, app, view, number)?)
        };
        Ok(screen)
    })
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
