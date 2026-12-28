//! One row, as `aulora-screens` describes it: words, a piece of a longer text, a switch, a tick,
//! one out of several, or someone with their picture. A list reuses its rows, so filling one
//! sets everything each time.

use std::{cell::RefCell, collections::HashMap};

use aulora_api::people::Status;
use aulora_screens::{
    pictures::Key,
    prose::{Kind, Prose},
    view::{Cells, Face, Row, Sign, Wide},
};
use aulora_tokens::{Color, Size, space};
use aulora_ui_android::{Host, widgets::*};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use super::{avatar, parts::mark, written};
use crate::{android::*, app::App};

// The parts of a row, from its start.
const FACE: jint = 0;
const MARK: jint = 1;
const WORDS: jint = 2;
const SWITCH: jint = 3;
const MORE: jint = 4;

// The words, from the top.
const TITLE: jint = 0;
const DETAIL: jint = 1;
const RULE: jint = 2;
const CELLS: jint = 3;
const PAGE: jint = 4;

// What lies on top of each other in a face, from the bottom.
const LETTERS: jint = 0;
const PICTURE: jint = 1;
const STATUS: jint = 2;

// Sizes in dp.
const FACE_SIDE: f32 = 40.;
const STATUS_SIDE: f32 = 12.;
const BOX_SIDE: f32 = 22.;
const BAR: f32 = 3.;
/// Room for the number of a row in a table.
const NUMBER: f32 = 40.;

// Values of public constants in the Android SDK.
const GRAVITY_CENTER: jint = 0x11;
const GRAVITY_START: jint = 0x80_0003;
const GRAVITY_END: jint = 0x80_0005;
const GRAVITY_TOP: jint = 0x30;
/// At the bottom, where a line ends.
const GRAVITY_CORNER: jint = 0x50 | 0x80_0005;
const IMPORTANT_FOR_ACCESSIBILITY_YES: jint = 1;

const WHITE: Color = Color(0xff_ffff);
const NO_PAGE: &str = "This page didn’t load.";

/// The numbers of the controls of a row: all of it, and the button at its end.
#[derive(Clone, Copy)]
pub struct Ids {
    pub row: jint,
    pub more: jint,
}

/// Adds a part of a row, with room behind it.
fn put_part(
    env: &mut Env,
    row: &LinearLayout,
    part: &View,
    width: jint,
    weight: f32,
    behind: jint,
) -> Result<()> {
    let layout = LinearLayoutParams::new(env, width, WRAP_CONTENT, weight)?;
    layout.set_margin_end(env, behind)?;
    let row: &ViewGroup = row.as_ref();
    row.add_view(env, part, &layout)
}

pub fn build<'local>(
    env: &mut Env<'local>,
    host: &Host,
    number: jint,
    ids: Ids,
) -> Result<View<'local>> {
    let style = &host.style;
    let palette = style.palette;
    let context: &Context = host.activity.as_ref();
    let gap = style.px(space(3));
    let row = LinearLayout::new(env, context)?;
    let view: &View = row.as_ref();
    full_width(env, view)?;
    view.set_id(env, ids.row)?;

    let face = new_face(env, host)?;
    put_part(env, &row, &face, WRAP_CONTENT, 0., gap)?;

    let sign = style.text(env, context, Size::Ui, palette.text, &style.strong)?;
    sign.set_gravity(env, GRAVITY_CENTER)?;
    hide(env, &sign)?;
    put_part(env, &row, sign.as_ref(), WRAP_CONTENT, 0., gap)?;

    let words = LinearLayout::new(env, context)?;
    words.set_orientation(env, VERTICAL)?;
    let title = style.text(env, context, Size::Copy, palette.text, &style.strong)?;
    let detail: TextView = MessageText::new(env, context)?.into();
    for text in [&title, &detail] {
        hide(env, text)?;
        add(env, &words, text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    detail.set_link_text_color(env, argb(palette.accent_text))?;
    let rule = View::new(env, context)?;
    rule.set_background_color(env, argb(palette.border))?;
    add(env, &words, &rule, MATCH_PARENT, style.px(1.), 0.)?;
    let cells = LinearLayout::new(env, context)?;
    add(env, &words, &cells, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    let page = new_page(env, host)?;
    add(env, &words, &page, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    put_part(env, &row, words.as_ref(), 0, 1., 0)?;

    // The row turns it. By itself it would be a second control for the same thing.
    let switch = Switch::new(env, context)?;
    let turned: &View = switch.as_ref();
    turned.set_clickable(env, false)?;
    turned.set_focusable(env, false)?;
    turned.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
    put_part(env, &row, turned, WRAP_CONTENT, 0., 0)?;

    let click = ButtonListener::new(env, host.id, number)?;
    let more = style.button(env, context, ids.more, "…", None, &click)?;
    put_part(env, &row, more.as_ref(), WRAP_CONTENT, 0., 0)?;
    Ok(row.into())
}

/// What a page says until its picture has come, and the picture on top of that.
fn new_page<'local>(env: &mut Env<'local>, host: &Host) -> Result<View<'local>> {
    let style = &host.style;
    let context: &Context = host.activity.as_ref();
    let page = FrameLayout::new(env, context)?;
    let group: &ViewGroup = page.as_ref();
    let muted = style.palette.text_muted;
    let words = style.text(env, context, Size::Ui, muted, &style.body)?;
    words.set_gravity(env, GRAVITY_CENTER)?;
    let picture = ImageView::new(env, context)?;
    let parts: [&View; 2] = [words.as_ref(), picture.as_ref()];
    for part in parts {
        part.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
        let layout = FrameLayoutParams::new(env, MATCH_PARENT, MATCH_PARENT, GRAVITY_CENTER)?;
        group.add_view(env, part, &layout)?;
    }
    Ok(page.into())
}

fn new_face<'local>(env: &mut Env<'local>, host: &Host) -> Result<View<'local>> {
    let style = &host.style;
    let context: &Context = host.activity.as_ref();
    let (whole, small) = (style.px(FACE_SIDE), style.px(STATUS_SIDE));
    let face = FrameLayout::new(env, context)?;
    let group: &ViewGroup = face.as_ref();
    let letters = style.text(env, context, Size::Ui, WHITE, &style.strong)?;
    letters.set_gravity(env, GRAVITY_CENTER)?;
    hide(env, &letters)?;
    let picture = ImageView::new(env, context)?;
    let middle = ScaleType::center_crop(env)?;
    picture.set_scale_type(env, &middle)?;
    let status = View::new(env, context)?;
    let parts: [(&View, jint); 3] = [
        (letters.as_ref(), whole),
        (picture.as_ref(), whole),
        (&status, small),
    ];
    for (part, side) in parts {
        part.set_important_for_accessibility(env, IMPORTANT_FOR_ACCESSIBILITY_NO)?;
        let layout = FrameLayoutParams::new(env, side, side, GRAVITY_CORNER)?;
        group.add_view(env, part, &layout)?;
    }
    Ok(face.into())
}

/// `#rrggbb`.
fn color(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    let is_whole = digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !is_whole {
        return None;
    }
    u32::from_str_radix(digits, 16).ok().map(Color)
}

/// A picture that isn't there yet.
struct Waiting {
    key: Key,
    view: Global<ImageView<'static>>,
    /// Behind a page, for what is to be said if it doesn't come.
    words: Option<Global<TextView<'static>>>,
}

/// Pictures that aren't there yet, by the rows that wait for them.
#[derive(Default)]
pub struct Faces(RefCell<HashMap<jlong, Waiting>>);

impl Faces {
    pub fn forget(&self, row: jlong) {
        let old = self.0.borrow_mut().remove(&row);
        drop(old);
    }

    /// Puts those in place that have come. The rows stay as they are.
    pub fn arrive(&self, env: &mut Env, app: &App) -> Result<()> {
        // Not while it is borrowed, because these call Android.
        let mut waiting = self.0.take();
        let mut shown = Vec::new();
        for (row, Waiting { key, view, words }) in &waiting {
            if let Some(picture) = app.picture(key) {
                view.set_image_bitmap(env, &**picture)?;
                show_if(env, view.as_ref(), true)?;
                shown.push(*row);
            } else if let Some(words) = words.as_ref().filter(|_| app.has_no_picture(key)) {
                set_text(env, words, NO_PAGE)?;
                shown.push(*row);
            }
        }
        waiting.retain(|row, _| !shown.contains(row));
        self.0.replace(waiting);
        Ok(())
    }

    fn wait(
        &self,
        row: jlong,
        key: Key,
        view: Global<ImageView<'static>>,
        words: Option<Global<TextView<'static>>>,
    ) {
        let waiting = Waiting { key, view, words };
        let old = self.0.borrow_mut().insert(row, waiting);
        drop(old);
    }

    /// Call it after [`Faces::show`], because a row waits for one picture only.
    fn show_page(
        &self,
        env: &mut Env,
        host: &Host,
        app: &App,
        view: &View,
        (row, page): (jlong, Option<&Wide>),
    ) -> Result<()> {
        show_if(env, view, page.is_some())?;
        let parts = env.new_cast_local_ref::<ViewGroup>(view)?;
        let words = parts.get_child_at(env, 0)?;
        let words = env.cast_local::<TextView>(words)?;
        let picture = parts.get_child_at(env, 1)?;
        let picture = env.cast_local::<ImageView>(picture)?;
        let Some(page) = page else {
            // It would only take memory.
            return picture.set_image_bitmap(env, Bitmap::null());
        };
        let style = &host.style;
        let width = style.width - 2 * style.px(space(4));
        // As high as it will be, so that nothing moves later.
        let height = page.height(f64::from(width)).round() as jint;
        let layout = LinearLayoutParams::new(env, MATCH_PARENT, height, 0.)?;
        view.set_layout_params(env, &layout)?;
        view.set_background_color(env, argb(style.palette.surface_2))?;
        let key = page.key(width);
        if let Some(found) = app.picture(&key) {
            set_text(env, &words, "")?;
            return picture.set_image_bitmap(env, &**found);
        }
        picture.set_image_bitmap(env, Bitmap::null())?;
        if app.has_no_picture(&key) {
            return set_text(env, &words, NO_PAGE);
        }
        set_text(env, &words, "Loading…")?;
        let (picture, words) = (env.new_global_ref(&picture)?, env.new_global_ref(&words)?);
        self.wait(row, key, picture, Some(words));
        Ok(())
    }

    fn show(
        &self,
        env: &mut Env,
        host: &Host,
        app: &App,
        view: &View,
        (row, face): (jlong, Option<&Face>),
    ) -> Result<()> {
        self.forget(row);
        show_if(env, view, face.is_some())?;
        let Some(face) = face else {
            return Ok(());
        };
        let style = &host.style;
        let palette = style.palette;
        let parts = env.new_cast_local_ref::<ViewGroup>(view)?;
        let side = style.px(FACE_SIDE);
        // The letters stand there only if Android can't paint the generated picture.
        let generated = match avatar::of(env, face, side) {
            Ok(painted) => Some(painted),
            Err(_) => {
                env.exception_clear();
                None
            }
        };
        let behind = color(&face.color).filter(|_| generated.is_none());
        let behind = behind.unwrap_or(palette.surface_3);
        let round = if face.is_square {
            // As in 1.x: 30 % of its width.
            style.px(FACE_SIDE * 0.3)
        } else {
            style.px(FACE_SIDE) / 2
        };
        put(env, &parts, LETTERS, &face.letters)?;
        let letters = parts.get_child_at(env, LETTERS)?;
        let picture = parts.get_child_at(env, PICTURE)?;
        for part in [&letters, &picture] {
            let shape = style.rounded(env, argb(behind), None)?;
            shape.set_corner_radius(env, round as f32)?;
            part.set_background(env, &shape)?;
        }
        // The picture gets the shape of what is behind it.
        picture.set_clip_to_outline(env, true)?;
        let picture = env.cast_local::<ImageView>(picture)?;
        let key = face.key(side);
        let found = key.as_ref().and_then(|key| app.picture(key));
        match (&found, &generated) {
            (Some(found), _) => picture.set_image_bitmap(env, &***found)?,
            // Also until the uploaded one has come.
            (None, Some(generated)) => picture.set_image_bitmap(env, &***generated)?,
            (None, None) => picture.set_image_bitmap(env, Bitmap::null())?,
        }
        show_if(
            env,
            picture.as_ref(),
            found.is_some() || generated.is_some(),
        )?;
        if let Some(key) = key.filter(|_| found.is_none()) {
            let picture = env.new_global_ref(&picture)?;
            self.wait(row, key, picture, None);
        }
        let status = parts.get_child_at(env, STATUS)?;
        show_if(env, &status, face.status.is_some())?;
        if let Some(how) = face.status {
            // A dot, a square, a bar and a ring, for whoever can't tell the colors apart.
            let whole = style.px(STATUS_SIDE);
            let (fill, border, height, round) = match how {
                Status::Online => (palette.success, palette.bg, whole, whole / 2),
                Status::Idle => (palette.away, palette.bg, whole, style.px(2.)),
                Status::Dnd => (palette.danger, palette.bg, whole * 2 / 3, whole / 3),
                Status::Offline => (palette.bg, palette.control, whole, whole / 2),
            };
            let dot = style.rounded(env, argb(fill), Some((2., border)))?;
            dot.set_corner_radius(env, round as f32)?;
            status.set_background(env, &dot)?;
            let layout = FrameLayoutParams::new(env, whole, height, GRAVITY_CORNER)?;
            status.set_layout_params(env, &layout)?;
        }
        Ok(())
    }
}

/// The cells of a table beside each other, all of the same width.
fn show_cells(env: &mut Env, host: &Host, view: &View, cells: Option<&Cells>) -> Result<()> {
    show_if(env, view, cells.is_some())?;
    let row = env.new_cast_local_ref::<LinearLayout>(view)?;
    let group: &ViewGroup = row.as_ref();
    group.remove_all_views(env)?;
    let Some(cells) = cells else {
        return Ok(());
    };
    let style = &host.style;
    let palette = style.palette;
    let context: &Context = host.activity.as_ref();
    let gap = style.px(space(2));
    if let Some(number) = &cells.number {
        let text = style.text(env, context, Size::Ui, palette.text_muted, &style.body)?;
        set_text(env, &text, number)?;
        hide(env, &text)?;
        put_part(env, &row, text.as_ref(), style.px(NUMBER), 0., gap)?;
    }
    for cell in &cells.all {
        let font = if cell.is_strong {
            &style.strong
        } else {
            &style.body
        };
        let text = style.text(env, context, Size::Ui, palette.text, font)?;
        set_text(env, &text, &cell.words)?;
        let side = if cell.is_end {
            GRAVITY_END
        } else {
            GRAVITY_START
        };
        text.set_gravity(env, side)?;
        hide(env, &text)?;
        put_part(env, &row, text.as_ref(), 0, 1., gap)?;
    }
    Ok(())
}

/// Draws what stands before the words: a box, a dot or a number, or the bar of a quote.
fn show_sign(env: &mut Env, host: &Host, view: &TextView, content: &Row) -> Result<()> {
    let style = &host.style;
    let palette = style.palette;
    let own: &View = view.as_ref();
    let kind = content.prose.as_ref().map(|prose| &prose.kind);
    let is_box = content.check.filter(|_| content.sign != Sign::Switch);
    let side = style.px(BOX_SIDE);
    let mut size = (WRAP_CONTENT, WRAP_CONTENT);
    let mut back = None;
    let (words, ink) = match (is_box, kind) {
        (Some(is_on), _) => {
            size = (side, side);
            let (fill, border) = if is_on {
                (argb(palette.accent), palette.accent)
            } else {
                (0, palette.control)
            };
            let shape = style.rounded(env, fill, Some((2., border)))?;
            let round = match content.sign {
                Sign::One => side / 2,
                _ => style.px(space(1)),
            };
            shape.set_corner_radius(env, round as f32)?;
            back = Some(shape);
            let words = match (is_on, content.sign) {
                (false, _) => "",
                (true, Sign::One) => "•",
                (true, _) => "✓",
            };
            (words, palette.on_accent)
        }
        (None, Some(Kind::Item(mark))) => (mark.as_str(), palette.text_muted),
        (None, Some(Kind::Added)) => ("+", palette.success),
        (None, Some(Kind::Removed)) => ("−", palette.danger),
        (None, Some(Kind::Quote)) => {
            size = (style.px(BAR), MATCH_PARENT);
            back = Some(style.rounded(env, argb(palette.accent), None)?);
            ("", palette.text)
        }
        _ => {
            return show_if(env, own, false);
        }
    };
    show_if(env, own, true)?;
    set_text(env, view, words)?;
    view.set_text_color(env, argb(ink))?;
    match back {
        Some(back) => own.set_background(env, &back)?,
        None => own.set_background(env, Drawable::null())?,
    }
    let layout = LinearLayoutParams::new(env, size.0, size.1, 0.)?;
    layout.set_margin_end(env, style.px(space(3)))?;
    own.set_layout_params(env, &layout)
}

/// A piece of a longer text.
fn show_prose(
    env: &mut Env,
    host: &Host,
    view: &TextView,
    words: &str,
    prose: &Prose,
) -> Result<()> {
    let style = &host.style;
    let palette = style.palette;
    let (size, font, ink) = match prose.kind {
        Kind::Heading(1) => (Size::Sub, &style.display, palette.text),
        Kind::Heading(2) => (Size::Head, &style.display, palette.text),
        Kind::Heading(_) => (Size::Copy, &style.strong, palette.text),
        Kind::Quote => (Size::Copy, &style.body, palette.text_muted),
        Kind::Code => (Size::Ui, &style.body, palette.text),
        _ => (Size::Copy, &style.body, palette.text),
    };
    style.dress(env, view, size, ink, font)?;
    let mut marks: Vec<Mark> = Vec::new();
    if prose.kind == Kind::Code {
        marks.push(Mark {
            from: 0,
            to: units(words),
            look: Look::Code,
        });
    }
    marks.extend(prose.marks.iter().map(|one| mark(palette, one)));
    set_rich_text(env, style, view, words, &marks)
}

/// The room around a row and its height, which differ between a control and a text.
fn space_out(env: &mut Env, host: &Host, row: &View, content: &Row) -> Result<()> {
    const MOST: u8 = 6;
    let style = &host.style;
    let (above, below) = match &content.prose {
        Some(prose) if prose.goes_on => (0, 1),
        Some(prose) if prose.is_heading() => (4, 1),
        Some(_) => (1, 1),
        None => (2, 2),
    };
    let side = style.px(space(4));
    // More than that would leave no room for the words.
    let indent = style.px(space(5)) * jint::from(content.depth.min(MOST));
    let (above, below) = (style.px(space(above)), style.px(space(below)));
    row.set_padding_relative(env, side + indent, above, side, below)?;
    let is_text = content.prose.is_some() && content.tap.is_none();
    let least = if is_text { 0 } else { style.px(TARGET) };
    row.set_minimum_height(env, least)
}

/// What a tap and a long press do, and what a screen reader says.
fn make_usable(
    env: &mut Env,
    host: &Host,
    number: jint,
    (row, detail): (&View, &TextView),
    content: &Row,
    when: Option<&str>,
) -> Result<()> {
    let role = match (content.check, content.sign) {
        (Some(is_on), Sign::Tick) => Role::Tick(is_on),
        (Some(is_on), Sign::Switch) => Role::Switch(is_on),
        (Some(is_on), Sign::One) => Role::One(is_on),
        (None, _) if content.tap.is_some() => Role::Button,
        (None, _) => Role::Text,
    };
    let does = content.tap.as_ref().map(|(_, does)| *does);
    let hold = content.more.is_some().then_some("More");
    if role == Role::Text && hold.is_none() {
        row.set_accessibility_delegate(env, AccessibilityDelegate::null())?;
    } else {
        describe_as(env, row, role, does, hold)?;
    }
    if does.is_some() {
        let click = ButtonListener::new(env, host.id, number)?;
        row.set_on_click_listener(env, &click)?;
        let touch = host.style.row_feedback(env)?;
        row.set_foreground(env, &touch)?;
    } else {
        row.set_on_click_listener(env, OnClickListener::null())?;
        row.set_clickable(env, false)?;
        row.set_foreground(env, Drawable::null())?;
    }
    if hold.is_some() {
        let press = CopyListener::new(env, host.id, number)?;
        row.set_on_long_click_listener(env, &press)?;
    } else {
        row.set_on_long_click_listener(env, OnLongClickListener::null())?;
        row.set_long_clickable(env, false)?;
    }
    row.set_accessibility_heading(env, content.is_heading)?;

    // Android offers the links of a text to a screen reader, but not those of a row.
    let has_links = content
        .prose
        .as_ref()
        .is_some_and(|prose| !prose.links().is_empty());
    let reads_text = has_links && role == Role::Text && hold.is_none();
    let detail: &View = detail.as_ref();
    let spoken = match when {
        Some(when) => format!("{}, {when}", content.spoken()),
        None => content.spoken(),
    };
    // A mere line between others is passed over.
    let is_silent = reads_text || spoken.is_empty();
    let importance = |is_read: bool| {
        if is_read {
            IMPORTANT_FOR_ACCESSIBILITY_YES
        } else {
            IMPORTANT_FOR_ACCESSIBILITY_NO
        }
    };
    detail.set_important_for_accessibility(env, importance(reads_text))?;
    name(env, row, if is_silent { "" } else { &spoken })?;
    row.set_important_for_accessibility(env, importance(!is_silent))
}

/// Fills a row that [`build`] made. `faces` has the pictures that it waits for, by `id`.
pub fn fill(
    env: &mut Env,
    host: &Host,
    app: &App,
    number: jint,
    (row, id, content): (&View, jlong, &Row),
    faces: &Faces,
) -> Result<()> {
    // Values of `DateUtils.FORMAT_*`: the time, the date, and short names.
    const WHEN: jint = 0x1 | 0x10 | 0x8_0000;
    let style = &host.style;
    let palette = style.palette;
    let line = env.new_cast_local_ref::<LinearLayout>(row)?;
    // A longer text begins at the top, beside its first line.
    let side = if content.prose.is_some() {
        GRAVITY_TOP
    } else {
        GRAVITY_CENTER_VERTICAL
    };
    line.set_gravity(env, side)?;
    space_out(env, host, row, content)?;
    let parts: &ViewGroup = line.as_ref();

    let face = parts.get_child_at(env, FACE)?;
    faces.show(env, host, app, &face, (id, content.face.as_ref()))?;
    let sign = parts.get_child_at(env, MARK)?;
    let sign = env.cast_local::<TextView>(sign)?;
    show_sign(env, host, &sign, content)?;

    let words = parts.get_child_at(env, WORDS)?;
    let words = env.cast_local::<ViewGroup>(words)?;
    let title = words.get_child_at(env, TITLE)?;
    let title = env.cast_local::<TextView>(title)?;
    show_title(env, host, &title, content)?;
    let when = match content.at {
        Some(at) => Some(written(env, host, at, WHEN)?),
        None => None,
    };
    let detail = words.get_child_at(env, DETAIL)?;
    let detail = env.cast_local::<TextView>(detail)?;
    let is_rule = matches!(&content.prose, Some(prose) if prose.kind == Kind::Divider);
    if let Some(prose) = &content.prose {
        show_prose(env, host, &detail, &content.detail, prose)?;
        show_if(env, detail.as_ref(), !is_rule)?;
    } else {
        let under = match &when {
            Some(when) if content.detail.is_empty() => when.clone(),
            Some(when) => format!("{when} · {}", content.detail),
            None => content.detail.clone(),
        };
        style.dress(env, &detail, Size::Ui, palette.text_muted, &style.body)?;
        set_text(env, &detail, &under)?;
        show_if(env, detail.as_ref(), !under.is_empty())?;
    }
    let rule = words.get_child_at(env, RULE)?;
    show_if(env, &rule, is_rule)?;
    let cells = words.get_child_at(env, CELLS)?;
    show_cells(env, host, &cells, content.cells.as_ref())?;
    let page = words.get_child_at(env, PAGE)?;
    faces.show_page(env, host, app, &page, (id, content.wide.as_ref()))?;
    if content.wide.is_some() {
        // They are only for TalkBack.
        show_if(env, title.as_ref(), false)?;
        show_if(env, detail.as_ref(), false)?;
    }

    let switch = parts.get_child_at(env, SWITCH)?;
    let is_on = content.check.filter(|_| content.sign == Sign::Switch);
    show_if(env, &switch, is_on.is_some())?;
    if let Some(is_on) = is_on {
        let switch = env.cast_local::<Switch>(switch)?;
        let (thumb, track) = if is_on {
            (palette.accent, palette.accent_soft)
        } else {
            (palette.control, palette.surface_3)
        };
        let thumb = ColorStateList::value_of(env, argb(thumb))?;
        let track = ColorStateList::value_of(env, argb(track))?;
        switch.set_thumb_tint_list(env, &thumb)?;
        switch.set_track_tint_list(env, &track)?;
        switch.set_checked(env, is_on)?;
    }

    let more = parts.get_child_at(env, MORE)?;
    show_if(env, &more, content.more.is_some())?;
    let about = if content.title.is_empty() {
        &content.detail
    } else {
        &content.title
    };
    name(env, &more, &format!("More for {about}"))?;
    make_usable(env, host, number, (row, &detail), content, when.as_deref())
}

fn show_title(env: &mut Env, host: &Host, view: &TextView, content: &Row) -> Result<()> {
    let style = &host.style;
    let palette = style.palette;
    let mut text = String::new();
    let mut marks = Vec::new();
    if let Some(color) = content.color.as_deref().and_then(color) {
        text += "●  ";
        marks.push(Mark {
            from: 0,
            to: 1,
            look: Look::Colored(color, None),
        });
    }
    text += &content.title;
    // A dot for new messages, and a number if someone meant this person.
    if let Some(badge) = &content.badge {
        text += "  ";
        text += badge.count.as_deref().unwrap_or("•");
    }
    let ink = if content.is_danger {
        palette.danger
    } else if content.is_heading {
        palette.text_muted
    } else {
        palette.text
    };
    view.set_text_color(env, argb(ink))?;
    set_rich_text(env, style, view, &text, &marks)?;
    show_if(env, view.as_ref(), !content.title.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_read_only_when_it_is_whole() {
        assert_eq!(color("#ff8800"), Some(Color(0xff_8800)));
        for wrong in ["", "#", "ff8800", "#ff88", "#ff88001", "#ff88zz", "#+f8800"] {
            assert_eq!(color(wrong), None, "{wrong}");
        }
    }
}
