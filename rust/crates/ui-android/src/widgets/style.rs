//! The app's look: Ember Loam colors, fonts and sizes, and the controls that
//! every screen is built from.

use aulora_tokens as tokens;
use jni::{
    Env,
    errors::Result,
    objects::{JObjectArray, JString},
    refs::Global,
    sys::{jfloat, jint},
};
use tokens::{Color, Palette, Scheme, Size};

use super::{add, add_state, argb, ripple, set_text, units};
use crate::{Host, android::*};

const TRANSPARENT: jint = 0;
const LAYOUT_DIRECTION_RTL: jint = 1;
const ORIENTATION_LANDSCAPE: jint = 2;
const UI_MODE_NIGHT_MASK: jint = 0x30;
const UI_MODE_NIGHT_YES: jint = 0x20;
/// Drawable states. Negated, a state must be absent.
const STATE_FOCUSED: jint = 0x0101_009c;
const STATE_PRESSED: jint = 0x0101_00a7;

/// Android's minimum touch target.
pub const TARGET: f32 = tokens::space(12);

fn px(density: f32, dp: f32) -> jint {
    (dp * density).round() as jint
}

fn bar(density: f32) -> jint {
    px(density, TARGET) + 2 * px(density, tokens::space(1))
}

/// Android recreates the activity when this changes, so it is read once.
fn scheme(ui_mode: jint) -> Scheme {
    if ui_mode & UI_MODE_NIGHT_MASK == UI_MODE_NIGHT_YES {
        Scheme::Dark
    } else {
        Scheme::Light
    }
}

pub struct Style {
    pub scheme: Scheme,
    /// That of the scheme.
    pub palette: &'static Palette,
    density: f32,
    /// How wide the window is, in pixels.
    pub width: jint,
    /// And how high, without the bar for going back.
    pub height: jint,
    /// How much larger somebody has made all letters.
    pub letters: f32,
    /// Whether the system's language is written from right to left.
    pub right_to_left: bool,
    /// The window is wider than it is high, so height is what is short.
    pub is_wide: bool,
    pub body: Global<Typeface<'static>>,
    pub strong: Global<Typeface<'static>>,
    pub display: Global<Typeface<'static>>,
}

impl Style {
    pub fn load(env: &mut Env, activity: &Activity) -> Result<Self> {
        let context: &Context = activity.as_ref();
        let resources = context.get_resources(env)?;
        let metrics = resources.get_display_metrics(env)?;
        let (density, width) = (metrics.density(env)?, metrics.width_pixels(env)?);
        let height = metrics.height_pixels(env)?;
        let configuration = resources.get_configuration(env)?;
        let ui_mode = configuration.ui_mode(env)?;
        let letters = configuration.font_scale(env)?;
        let is_wide = configuration.orientation(env)? == ORIENTATION_LANDSCAPE;
        let right_to_left = configuration.get_layout_direction(env)? == LAYOUT_DIRECTION_RTL;
        let assets = context.get_assets(env)?;
        let mut font = |path: &str| -> Result<Global<Typeface<'static>>> {
            let path = env.new_string(path)?;
            let font = Typeface::create_from_asset(env, &assets, &path)?;
            env.new_global_ref(&font)
        };
        let scheme = scheme(ui_mode);
        Ok(Self {
            scheme,
            palette: scheme.palette(),
            density,
            width,
            height,
            letters,
            right_to_left,
            is_wide,
            body: font("fonts/dmsans-400.ttf")?,
            strong: font("fonts/dmsans-600.ttf")?,
            display: font("fonts/spacegrotesk-600.ttf")?,
        })
    }

    pub fn px(&self, dp: f32) -> jint {
        px(self.density, dp)
    }

    /// The other way round.
    pub fn dp(&self, px: jint) -> f32 {
        px as f32 / self.density
    }

    /// The height of a control with the padding of its bar, in pixels. Each part is rounded
    /// by itself, as it is on screen, or a pixel would be missing on some of them.
    pub fn bar(&self) -> jint {
        bar(self.density)
    }

    /// Padding in Ember Loam's 4-unit steps.
    pub fn pad(&self, env: &mut Env, view: &View, across: u16, down: u16) -> Result<()> {
        let across = self.px(tokens::space(across));
        let down = self.px(tokens::space(down));
        view.set_padding(env, across, down, across, down)
    }

    pub fn text<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        size: Size,
        color: Color,
        font: &Typeface,
    ) -> Result<TextView<'local>> {
        let text = TextView::new(env, context)?;
        self.dress(env, &text, size, color, font)?;
        Ok(text)
    }

    /// Sizes are in `sp`, so they follow the system font size.
    pub fn dress(
        &self,
        env: &mut Env,
        text: &TextView,
        size: Size,
        color: Color,
        font: &Typeface,
    ) -> Result<()> {
        text.set_text_size(env, size as i32 as jfloat)?;
        text.set_text_color(env, argb(color))?;
        text.set_typeface(env, font)
    }

    /// Without a `fill`, only the label shows until the button is touched or focused.
    pub fn button<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        id: jint,
        label: &str,
        fill: Option<Color>,
        click: &ButtonListener,
    ) -> Result<Button<'local>> {
        let button = Button::new(env, context)?;
        let text: &TextView = button.as_ref();
        let color = if fill.is_some() {
            self.palette.on_accent
        } else {
            self.palette.accent_text
        };
        self.dress(env, text, Size::Copy, color, &self.strong)?;
        text.set_all_caps(env, false)?;
        set_text(env, text, label)?;
        let view: &View = button.as_ref();
        view.set_id(env, id)?;
        let across = if fill.is_some() { 4 } else { 2 };
        let shape = self.rounded(env, fill.map_or(TRANSPARENT, argb), None)?;
        let mask = self.rounded(env, argb(color), None)?;
        let touch = ripple(env, color, shape.as_ref(), mask.as_ref())?;
        view.set_background(env, &touch)?;
        // Inset, so the ring contrasts with the button and not with the screen.
        let ring = self.rounded(env, TRANSPARENT, Some((2., color)))?;
        let ring = InsetDrawable::new(env, &ring, self.px(3.))?;
        let focus = StateListDrawable::new(env)?;
        add_state(env, &focus, &[STATE_FOCUSED], ring.as_ref())?;
        view.set_foreground(env, &focus)?;
        self.pad(env, view, across, 2)?;
        view.set_minimum_height(env, self.px(TARGET))?;
        view.set_minimum_width(env, self.px(TARGET))?;
        view.set_on_click_listener(env, click)?;
        Ok(button)
    }

    /// Touch and keyboard feedback for a list row.
    pub fn row_feedback<'local>(&self, env: &mut Env<'local>) -> Result<RippleDrawable<'local>> {
        let ring = self.rounded(env, TRANSPARENT, Some((2., self.palette.focus)))?;
        let focus = StateListDrawable::new(env)?;
        // The list can hold focus during a touch, which needs only the ripple.
        let states = [STATE_FOCUSED, -STATE_PRESSED];
        add_state(env, &focus, &states, ring.as_ref())?;
        let mask = ColorDrawable::new(env, argb(self.palette.text))?;
        ripple(env, self.palette.text, focus.as_ref(), mask.as_ref())
    }

    /// `border` is a width in dp and a color.
    pub fn rounded<'local>(
        &self,
        env: &mut Env<'local>,
        fill: jint,
        border: Option<(f32, Color)>,
    ) -> Result<GradientDrawable<'local>> {
        let shape = GradientDrawable::new(env)?;
        shape.set_color(env, fill)?;
        shape.set_corner_radius(env, tokens::space(3) * self.density)?;
        if let Some((width, color)) = border {
            shape.set_stroke(env, self.px(width), argb(color))?;
        }
        Ok(shape)
    }

    /// For prose, which autofill has no business with.
    pub fn field<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        hint: &str,
        text: &str,
        input_type: jint,
        ime_options: jint,
    ) -> Result<EditText<'local>> {
        let edit: EditText = ProseField::new(env, context)?.into();
        self.outfit(env, &edit, hint, text, input_type, ime_options)?;
        Ok(edit)
    }

    /// For a message, which can have files too. See [`Screen::handed`](crate::Screen::handed).
    pub fn message_field<'local>(
        &self,
        env: &mut Env<'local>,
        host: &Host,
        screen: jint,
        hint: &str,
        input_type: jint,
        ime_options: jint,
    ) -> Result<EditText<'local>> {
        let context: &Context = host.activity.as_ref();
        let edit: EditText = MessageField::new(env, host.id, screen, context)?.into();
        self.outfit(env, &edit, hint, "", input_type, ime_options)?;
        Ok(edit)
    }

    /// For a form. A password manager may fill it in, if `autofill` is one of the hints
    /// that Android knows.
    pub fn form_field<'local>(
        &self,
        env: &mut Env<'local>,
        context: &Context,
        hint: &str,
        text: &str,
        input_type: jint,
        autofill: &str,
    ) -> Result<EditText<'local>> {
        /// The action key closes the keyboard, and in landscape no editor covers the form.
        const IME_OPTIONS: jint = 0x1000_0000 | 0x0200_0000 | 6;
        let edit = EditText::new(env, context)?;
        self.outfit(env, &edit, hint, text, input_type, IME_OPTIONS)?;
        if !autofill.is_empty() {
            let autofill = env.new_string(autofill)?;
            let hints = JObjectArray::<JString>::new(env, 1, &autofill)?;
            let view: &View = edit.as_ref();
            view.set_autofill_hints(env, &hints)?;
        }
        Ok(edit)
    }

    fn outfit(
        &self,
        env: &mut Env,
        edit: &EditText,
        hint: &str,
        text: &str,
        input_type: jint,
        ime_options: jint,
    ) -> Result<()> {
        let field: &TextView = edit.as_ref();
        field.set_input_type(env, input_type)?;
        // Afterwards, because the type of a password brings a font of its own.
        self.dress(env, field, Size::Copy, self.palette.text, &self.body)?;
        field.set_ime_options(env, ime_options)?;
        // TalkBack reads the hint as the field's label.
        let hint = env.new_string(hint)?;
        field.set_hint(env, &hint)?;
        field.set_hint_text_color(env, argb(self.palette.text_muted))?;
        set_text(env, field, text)?;
        edit.set_selection(env, units(text))?;
        let view: &View = edit.as_ref();
        let fill = argb(self.palette.surface_1);
        let focused = self.rounded(env, fill, Some((2., self.palette.focus)))?;
        let idle = self.rounded(env, fill, Some((1., self.palette.control)))?;
        let shape = StateListDrawable::new(env)?;
        // Android draws the first match, and an empty set matches everything.
        add_state(env, &shape, &[STATE_FOCUSED], focused.as_ref())?;
        add_state(env, &shape, &[], idle.as_ref())?;
        view.set_background(env, &shape)?;
        self.pad(env, view, 3, 2)?;
        view.set_minimum_height(env, self.px(TARGET))
    }

    /// The space between two fields, one above the other.
    pub fn gap_below(&self, env: &mut Env, context: &Context, column: &LinearLayout) -> Result<()> {
        let gap = View::new(env, context)?;
        add(env, column, &gap, 0, self.px(tokens::space(2)), 0.)
    }

    /// The space between a field and the button after it.
    pub fn gap(&self, env: &mut Env, context: &Context, bar: &LinearLayout) -> Result<()> {
        let gap = View::new(env, context)?;
        add(env, bar, &gap, self.px(tokens::space(2)), 0, 0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 420 dpi, a control that kept 56 dp for its bar got 125 pixels of its 126.
    #[test]
    fn a_bar_has_room_for_its_whole_control() {
        assert_eq!((px(2.625, TARGET), px(2.625, 56.)), (126, 147));
        assert_eq!(bar(2.625), 148);
        assert_eq!(bar(2.), 112);
    }

    #[test]
    fn only_night_mode_is_dark() {
        // The low bits are the device type. Zero night bits mean undefined,
        // for which Android also picks the light resources.
        assert_eq!(scheme(0x21), Scheme::Dark);
        assert_eq!(scheme(0x11), Scheme::Light);
        assert_eq!(scheme(0x01), Scheme::Light);
    }
}
