//! Moves between search results, when a conversation has more than one.

use aulora_tokens::Size;
use jni::{Env, errors::Result, refs::Global};

use super::{NEWER_BUTTON, OLDER_BUTTON};
use crate::{android::*, session::Session, widgets::*};

pub struct Steps {
    bar: Global<LinearLayout<'static>>,
    place: Global<TextView<'static>>,
}

impl Steps {
    /// The current place among the matches, with a button for each direction, at
    /// the end of the title's row.
    pub fn new(
        env: &mut Env,
        session: &Session,
        header: &LinearLayout,
        place: (usize, usize),
        click: &ButtonListener,
    ) -> Result<Self> {
        let style = &session.style;
        let context: &Context = session.activity.as_ref();
        let bar = LinearLayout::new(env, context)?;
        bar.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
        let text = style.text(env, context, Size::Ui, style.palette.text, &style.body)?;
        set_place(env, &text, place)?;
        add(env, &bar, &text, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        for (id, arrow, label) in [
            (OLDER_BUTTON, "↑", "Older match"),
            (NEWER_BUTTON, "↓", "Newer match"),
        ] {
            let button = style.button(env, context, id, arrow, None, click)?;
            name(env, button.as_ref(), label)?;
            // A themed Button can otherwise reserve 88 dp per arrow, squeezing
            // the conversation title to a few characters per line.
            add(env, &bar, &button, style.px(TARGET), WRAP_CONTENT, 0.)?;
        }
        add(env, header, &bar, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
        Ok(Self {
            bar: env.new_global_ref(&bar)?,
            place: env.new_global_ref(&text)?,
        })
    }

    pub fn hide(&self, env: &mut Env) -> Result<()> {
        show_if(env, self.bar.as_ref(), false)
    }

    /// TalkBack stays on the button, so this also reads out where it led.
    pub fn show(&self, env: &mut Env, place: (usize, usize), message: &str) -> Result<()> {
        set_place(env, &self.place, place)?;
        let (at, count) = place;
        say(
            env,
            self.place.as_ref(),
            &format!("{at} of {count}. {message}"),
        )
    }
}

/// Shows “2/3”, which TalkBack reads with what it counts.
fn set_place(env: &mut Env, view: &TextView, (at, count): (usize, usize)) -> Result<()> {
    set_text(env, view, &format!("{at}/{count}"))?;
    name(env, view.as_ref(), &format!("Match {at} of {count}"))
}
