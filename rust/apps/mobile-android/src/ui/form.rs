//! Text, fields and buttons, in a column that scrolls.

use std::{cell::Cell, iter, rc::Rc};

use aulora_screens::{
    pictures::Key,
    view::{self, Action, Kind, Typed},
};
use aulora_tokens::Size;
use aulora_ui_android::{Base, Goes, Host, Screen, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jfloat, jint},
};

use super::{
    FIRST_BUTTON,
    page::PageTouches,
    parts::Buttons,
    play::{Controls, Spot},
    say_status, status_line,
};
use crate::{android::*, app::App};

/// The longest side of a picture on a screen of its own, in pixels.
const LARGE: jint = 2048;
/// The number of the button beside the first password, before those of the form. The next one is
/// one lower.
const REVEAL: jint = FIRST_BUTTON - 1;
const SHOW: &str = "Show password";
const HIDE: &str = "Hide password";
/// Of a password that can be read. It is a value of `InputType`.
const READABLE: jint = 0x1 | 0x90;
/// The space beside a film, on both sides together.
const BESIDE: f32 = 32.;
/// How much of the window's height a film takes at most.
const TALLEST: f32 = 0.6;
const NO_PICTURE: &str = "This picture can’t be shown here. Save it to open it.";

pub struct Form {
    app: Rc<App>,
    base: Base,
    status: Global<TextView<'static>>,
    picture: Option<(Key, Global<ImageView<'static>>)>,
    fields: Vec<(Kind, Global<EditText<'static>>)>,
    buttons: Buttons,
    reveals: Vec<Reveal>,
    /// If something plays here.
    controls: Option<Controls>,
    touches: PageTouches,
}

/// Lets someone read the password that they type.
struct Reveal {
    field: Global<EditText<'static>>,
    button: Global<Button<'static>>,
    is_shown: Cell<bool>,
}

impl Reveal {
    fn turn(&self, env: &mut Env, host: &Host) -> Result<()> {
        let shows = !self.is_shown.replace(!self.is_shown.get());
        let kind = if shows {
            READABLE
        } else {
            input(Kind::Password).0
        };
        let at = cursor(env, &self.field)?;
        let style = &host.style;
        let text: &TextView = self.field.as_ref();
        text.set_input_type(env, kind)?;
        // Each type brings a font of its own, and forgets the cursor.
        style.dress(env, text, Size::Copy, style.palette.text, &style.body)?;
        if let Some(at) = at {
            restore_cursor(env, &self.field, at)?;
        }
        set_text(env, self.button.as_ref(), if shows { HIDE } else { SHOW })
    }
}

/// What Android's keyboard should offer, and what a password manager may fill in. The
/// numbers are values of `InputType`.
fn input(kind: Kind) -> (jint, &'static str) {
    const TEXT: jint = 0x1;
    const NO_SUGGESTIONS: jint = 0x8_0000;
    const CAPITAL_WORDS: jint = 0x2000;
    match kind {
        Kind::Address | Kind::Invite => (TEXT | 0x10, ""),
        // It stands above a list instead.
        Kind::Search | Kind::SearchCards | Kind::SearchNotes | Kind::Find | Kind::FindFile => {
            (TEXT, "")
        }
        Kind::Email => (TEXT | 0x20, "username"),
        Kind::Password | Kind::CurrentPassword => (TEXT | 0x80, "password"),
        Kind::NewPassword | Kind::ChangedPassword => (TEXT | 0x80, "newPassword"),
        Kind::Name => (TEXT | 0x60 | CAPITAL_WORDS, "personName"),
        Kind::Workspace => (TEXT | CAPITAL_WORDS, ""),
        // Neither the keyboard nor a password manager should learn it.
        Kind::SetupToken => (TEXT | NO_SUGGESTIONS, ""),
        // A backup code has letters too.
        Kind::Code => (TEXT | NO_SUGGESTIONS, "2faAppOTPCode"),
    }
}

impl Form {
    pub fn new(
        env: &mut Env,
        host: &Host,
        app: Rc<App>,
        view: &view::View,
        number: jint,
    ) -> Result<Self> {
        let shape = &view.shape;
        let style = &host.style;
        let context: &Context = host.activity.as_ref();
        let heading = Heading {
            title: &shape.title,
            note: None,
            goes_back: shape.goes_back,
        };
        let frame = Frame::new(env, host, number, &heading, style.palette.bg)?;
        let column = LinearLayout::new(env, context)?;
        column.set_orientation(env, VERTICAL)?;
        style.pad(env, column.as_ref(), 4, 2)?;
        // Large text in landscape can need more room than there is, so it scrolls.
        let touches = PageTouches::on(env, host, number, (&frame.root, &column), &column)?;

        let controls = match app.track().0.zip(shape.plays.clone()) {
            Some((track, file)) => {
                let metrics = context.get_resources(env)?.get_display_metrics(env)?;
                let wide = (metrics.width_pixels(env)? - style.px(BESIDE)).max(1) as f32;
                let high = metrics.height_pixels(env)? as f32 * TALLEST;
                let spot = Spot {
                    file,
                    name: None,
                    most: Some((wide, high)),
                };
                let place = (&column, &frame.click);
                Some(Controls::new(env, host, place, &track.kind, spot, None)?)
            }
            None => None,
        };
        if let Some(words) = &shape.text {
            let text = style.text(env, context, Size::Copy, style.palette.text, &style.body)?;
            set_text(env, &text, words)?;
            style.pad(env, text.as_ref(), 0, 2)?;
            add(env, &column, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        }
        let mut picture = None;
        if let Some((account, what)) = &shape.picture {
            let image = ImageView::new(env, context)?;
            // As wide as the screen, and as high as that makes it.
            image.set_adjust_view_bounds(env, true)?;
            name(env, image.as_ref(), &shape.title)?;
            add(env, &column, &image, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            style.gap_below(env, context, &column)?;
            let key = Key {
                account: *account,
                what: what.clone(),
                side: LARGE,
            };
            picture = Some((key, env.new_global_ref(&image)?));
        }
        let mut fields = Vec::new();
        let mut reveals = Vec::new();
        for kind in &shape.fields {
            let (input_type, autofill) = input(*kind);
            let typed = app.typed(*kind);
            let field =
                style.form_field(env, context, kind.label(), &typed, input_type, autofill)?;
            add(env, &column, &field, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            style.gap_below(env, context, &column)?;
            if kind.is_secret() {
                let id = REVEAL - reveals.len() as jint;
                let button = style.button(env, context, id, SHOW, None, &frame.click)?;
                add(env, &column, &button, WRAP_CONTENT, WRAP_CONTENT, 0.)?;
                reveals.push(Reveal {
                    field: env.new_global_ref(&field)?,
                    button: env.new_global_ref(&button)?,
                    is_shown: Cell::new(false),
                });
            }
            fields.push((*kind, env.new_global_ref(&field)?));
        }
        // Between the fields and the buttons, where someone looks after a tap.
        let status = status_line(env, host)?;
        style.pad(env, status.as_ref(), 0, 2)?;
        add(env, &column, &status, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let buttons = Buttons::new(env, host, number, &column, (FIRST_BUTTON, true))?;
        buttons.show(env, host, &shape.buttons)?;
        Ok(Self {
            app,
            status: env.new_global_ref(&status)?,
            picture,
            fields,
            buttons,
            reveals,
            controls,
            touches,
            base: Base::new(env, frame)?,
        })
    }

    fn typed(&self, env: &mut Env) -> Result<Typed> {
        let mut typed = Typed::default();
        for (kind, field) in &self.fields {
            typed.put(*kind, text_of(env, field.as_ref())?);
        }
        Ok(typed)
    }
}

impl Screen for Form {
    fn root(&self) -> &View<'static> {
        &self.base.root
    }

    fn base(&self) -> Option<&Base> {
        Some(&self.base)
    }

    fn line_pressed(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.open_call(env)
    }

    fn fill(&self, env: &mut Env, host: &Host) -> Result<()> {
        if let Some((kind, cursor, keyboard)) = self.app.take_cursor()
            && let Some((_, field)) = self.fields.iter().find(|(own, _)| *own == kind)
        {
            restore_cursor(env, field, cursor)?;
            host.open_keyboard_at_start(env, keyboard)?;
        }
        self.refresh(env, host)
    }

    fn collect(&self, env: &mut Env, host: &Host) -> Result<()> {
        let typed = self.typed(env)?;
        self.app.remember(&typed);
        for (kind, field) in &self.fields {
            if let Some(cursor) = cursor(env, field)? {
                self.app.leave_cursor(*kind, cursor, host.has_keyboard());
            }
        }
        Ok(())
    }

    fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.touches.close(env)?;
        self.base.close(env, host)
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, host: &Host, id: jint, _: &View) -> Result<()> {
        let mut reveals = self.reveals.iter().zip((0..=REVEAL).rev());
        let reveal = reveals.find(|(_, own)| *own == id);
        let action = match (self.touches.take(reveal.is_some()), reveal) {
            // It has just moved, and a line above it is enough for that.
            (Some(name), _) => self.buttons.named(env, name, self.touches.across())?,
            (None, Some((reveal, _))) => return reveal.turn(env, host),
            (None, None) => {
                if let Some(controls) = &self.controls
                    && controls.click(env, &self.app, id)?
                {
                    return Ok(());
                }
                self.buttons.action(id)
            }
        };
        let Some(action) = action else {
            return Ok(());
        };
        let typed = self.typed(env)?;
        self.app.act(env, &action, &typed)
    }

    fn touched(
        &self,
        env: &mut Env,
        _: &Host,
        action: jint,
        place: (jfloat, jfloat),
    ) -> Result<Goes> {
        self.touches.touched(env, action, place)
    }

    fn page_scrolled(&self, _: &mut Env, by: jint) -> Result<()> {
        self.touches.scrolled(by);
        Ok(())
    }

    fn laid_out(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.touches
            .laid_out(env, &self.buttons, None, iter::empty())
    }

    fn later(&self, env: &mut Env) -> Result<()> {
        if self.touches.later(env)? {
            Host::refresh_all(env)?;
        }
        Ok(())
    }

    fn refresh(&self, env: &mut Env, host: &Host) -> Result<()> {
        let Some(view) = self.app.view() else {
            return Ok(());
        };
        let mut status = view.status.as_deref();
        if let Some((key, image)) = &self.picture {
            if let Some(picture) = self.app.picture(key) {
                image.set_image_bitmap(env, &**picture)?;
            } else if self.app.has_no_picture(key) {
                status = status.or(Some(NO_PICTURE));
            } else {
                status = status.or(Some("Loading…"));
            }
        }
        if let Some(controls) = &self.controls {
            controls.show(env, self.app.playing.player().as_ref())?;
        }
        say_status(env, &self.status, status)?;
        if !self.touches.holds() {
            self.buttons.show(env, host, &view.shape.buttons)?;
        }
        self.buttons.wait(env, view.busy)
    }
}
