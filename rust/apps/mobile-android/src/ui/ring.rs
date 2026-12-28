//! A call that rings: a card over whatever is open, with who calls and the answers. What is
//! below it stays as usable as before, so nobody is stopped in the middle of a word. A tap that
//! was for something else doesn't answer: see [`Guard`].

use std::{cell::RefCell, rc::Rc};

use aulora_api::Id;
use aulora_screens::{calling::Ringing, view::Typed};
use aulora_tokens::{Size, space};
use aulora_ui_android::{Host, OVER_BUTTON, widgets::*};
use jni::{Env, errors::Result};

use super::{
    guard::Guard,
    parts::Buttons,
    row::{Faces, new_face, put_part},
};
use crate::{android::*, app::App};

/// The card of one window.
#[derive(Default)]
pub struct Card {
    shown: RefCell<Option<Shown>>,
    /// The call that a screen reader has heard of. The card is laid again over each new screen.
    said: RefCell<Option<Id>>,
}

struct Shown {
    /// Without its sound, which changes nothing here.
    ringing: Ringing,
    faces: Faces,
}

impl Card {
    /// Another screen has taken its place, and the card with it.
    pub fn is_gone(&self) {
        drop(self.shown.take());
    }

    /// Shows it, or takes it away. Whether another call rings now, which a screen reader says.
    pub fn show(
        &self,
        env: &mut Env,
        host: &Host,
        (app, guard): (&Rc<App>, &Rc<Guard>),
        ringing: Option<Ringing>,
    ) -> Result<bool> {
        guard.rings(ringing.as_ref().map(|ringing| ringing.call.clone()));
        let Some(mut ringing) = ringing else {
            self.said.replace(None);
            if self.shown.take().is_some() {
                host.clear_over(env)?;
            }
            return Ok(false);
        };
        ringing.makes_sound = false;
        if let Some(shown) = self.shown.borrow().as_ref()
            && shown.ringing == ringing
        {
            shown.faces.arrive(env, app)?;
            return Ok(false);
        }
        let faces = Faces::default();
        lay(env, host, (app, guard), &ringing, &faces)?;
        let call = Some(ringing.call.clone());
        let old = self.shown.replace(Some(Shown { ringing, faces }));
        drop(old);
        Ok(self.said.replace(call.clone()) != call)
    }
}

/// What a screen reader says when it begins.
pub fn spoken(ringing: &Ringing) -> String {
    let lines: Vec<&str> = ringing.text.lines().collect();
    format!("{}. {}", ringing.title, lines.join(". "))
}

fn lay(
    env: &mut Env,
    host: &Host,
    (app, guard): (&Rc<App>, &Rc<Guard>),
    ringing: &Ringing,
    faces: &Faces,
) -> Result<()> {
    let number = host.number();
    let style = &host.style;
    let palette = style.palette;
    let context: &Context = host.activity.as_ref();
    let outer = LinearLayout::new(env, context)?;
    outer.set_orientation(env, VERTICAL)?;
    let edge = LinearLayout::new(env, context)?;
    edge.set_orientation(env, VERTICAL)?;
    style.pad(env, edge.as_ref(), 2, 2)?;
    add(env, &outer, &edge, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    let card = LinearLayout::new(env, context)?;
    card.set_orientation(env, VERTICAL)?;
    let view: &View = card.as_ref();
    let border = Some((2., palette.accent));
    let shape = style.rounded(env, argb(palette.surface_2), border)?;
    view.set_background(env, &shape)?;
    style.pad(env, view, 3, 3)?;
    // Otherwise a finger beside a button would reach what is below.
    view.set_clickable(env, true)?;
    view.set_focusable(env, false)?;
    view.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
    add(env, &edge, &card, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    let line = LinearLayout::new(env, context)?;
    line.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
    let face = new_face(env, host)?;
    put_part(env, &line, &face, WRAP_CONTENT, 0., style.px(space(3)))?;
    faces.show(env, host, app, &face, (0, Some(&ringing.face)))?;
    let words = LinearLayout::new(env, context)?;
    words.set_orientation(env, VERTICAL)?;
    let title = style.text(env, context, Size::Head, palette.text, &style.strong)?;
    set_text(env, &title, &ringing.title)?;
    let text = style.text(env, context, Size::Ui, palette.text, &style.body)?;
    set_text(env, &text, &ringing.text)?;
    for text in [&title, &text] {
        add(env, &words, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    add(env, &line, &words, 0, WRAP_CONTENT, 1.)?;
    add(env, &card, &line, MATCH_PARENT, WRAP_CONTENT, 0.)?;

    style.gap_below(env, context, &card)?;
    let buttons = Buttons::new(env, host, number, &card, (OVER_BUTTON, false))?;
    buttons.show(env, host, &ringing.buttons)?;
    let (app, guard) = (app.clone(), guard.clone());
    host.lay_over(env, outer.as_ref(), move |env, id| {
        match buttons.action(id) {
            Some(action) => {
                guard.card_used();
                app.act(env, &action, &Typed::default())
            }
            None => Ok(()),
        }
    })
}
