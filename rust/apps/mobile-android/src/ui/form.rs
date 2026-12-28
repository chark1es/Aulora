//! Text, fields and buttons, in a column that scrolls.

use std::rc::Rc;

use aulora_api::attachments::Variant;
use aulora_screens::{
    pictures::Key,
    view::{self, Action, Kind, Typed},
};
use aulora_tokens::Size;
use aulora_ui_android::{Base, Host, Screen, widgets::*};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::{FIRST_BUTTON, add_buttons, say_status, status_line};
use crate::{android::*, app::App};

/// The longest side of a picture on a screen of its own, in pixels.
const LARGE: jint = 2048;
const NO_PICTURE: &str = "This picture can’t be shown here. Save it to open it.";

pub struct Form {
    app: Rc<App>,
    base: Base,
    status: Global<TextView<'static>>,
    picture: Option<(Key, Global<ImageView<'static>>)>,
    fields: Vec<(Kind, Global<EditText<'static>>)>,
    buttons: Vec<(Action, Global<Button<'static>>)>,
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
        Kind::Search => (TEXT, ""),
        Kind::Email => (TEXT | 0x20, "username"),
        Kind::Password | Kind::CurrentPassword => (TEXT | 0x80, "password"),
        Kind::NewPassword | Kind::ChangedPassword => (TEXT | 0x80, "newPassword"),
        Kind::Name => (TEXT | 0x60 | CAPITAL_WORDS, "personName"),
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
        // Large text in landscape can need more room than there is.
        let scroll = ScrollView::new(env, context)?;
        add(env, &frame.root, &scroll, MATCH_PARENT, 0, 1.)?;
        let column = LinearLayout::new(env, context)?;
        column.set_orientation(env, VERTICAL)?;
        style.pad(env, column.as_ref(), 4, 2)?;
        let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        let group: &ViewGroup = scroll.as_ref();
        let child: &View = column.as_ref();
        group.add_view(env, child, &layout)?;

        if let Some(words) = &shape.text {
            let text = style.text(env, context, Size::Copy, style.palette.text, &style.body)?;
            set_text(env, &text, words)?;
            style.pad(env, text.as_ref(), 0, 2)?;
            add(env, &column, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        }
        let mut picture = None;
        if let Some((account, file)) = &shape.picture {
            let image = ImageView::new(env, context)?;
            // As wide as the screen, and as high as that makes it.
            image.set_adjust_view_bounds(env, true)?;
            name(env, image.as_ref(), &shape.title)?;
            add(env, &column, &image, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            style.gap_below(env, context, &column)?;
            let key = Key {
                account: *account,
                file: file.clone(),
                variant: Variant::Original,
                side: LARGE,
            };
            picture = Some((key, env.new_global_ref(&image)?));
        }
        let mut fields = Vec::new();
        for kind in &shape.fields {
            let (input_type, autofill) = input(*kind);
            let typed = app.typed(*kind);
            let field =
                style.form_field(env, context, kind.label(), &typed, input_type, autofill)?;
            add(env, &column, &field, MATCH_PARENT, WRAP_CONTENT, 0.)?;
            style.gap_below(env, context, &column)?;
            fields.push((*kind, env.new_global_ref(&field)?));
        }
        // Between the fields and the buttons, where someone looks after a tap.
        let status = status_line(env, host)?;
        style.pad(env, status.as_ref(), 0, 2)?;
        add(env, &column, &status, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let mut buttons = Vec::new();
        let built = add_buttons(env, host, &column, &frame.click, &shape.buttons)?;
        for (button, view) in shape.buttons.iter().zip(&built) {
            buttons.push((button.action.clone(), env.new_global_ref(view)?));
        }
        Ok(Self {
            app,
            status: env.new_global_ref(&status)?,
            picture,
            fields,
            buttons,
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
        self.base.close(env, host)
    }

    fn back(&self, env: &mut Env, _: &Host) -> Result<()> {
        self.app.act(env, &Action::Back, &Typed::default())
    }

    fn click(&self, env: &mut Env, _: &Host, id: jint, _: &View) -> Result<()> {
        let index = usize::try_from(id - FIRST_BUTTON).ok();
        let Some((action, _)) = index.and_then(|index| self.buttons.get(index)) else {
            return Ok(());
        };
        let typed = self.typed(env)?;
        self.app.act(env, action, &typed)
    }

    fn refresh(&self, env: &mut Env, _: &Host) -> Result<()> {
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
        say_status(env, &self.status, status)?;
        for (action, button) in &self.buttons {
            // Nobody should have to wait for a way out.
            let waits = view.busy && *action != Action::Back;
            let button: &View = button.as_ref();
            button.set_enabled(env, !waits)?;
        }
        Ok(())
    }
}
