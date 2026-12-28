//! What every screen starts from: a column with a header.

use aulora_tokens::{Color, Size};
use jni::{Env, errors::Result, sys::jint};

use super::*;
use crate::{host::Host, insets, older};

/// The Back button in the header. Screens number their own controls from 100.
pub const BACK_BUTTON: jint = 1;
/// The line under the title.
pub const LINE_BUTTON: jint = 2;

/// What the header of a screen says.
pub struct Heading<'a> {
    /// Also read out when the screen opens.
    pub title: &'a str,
    /// A short line under the title, and what a screen reader says for it.
    pub note: Option<(&'a str, &'a str)>,
    /// Whether there is a Back button.
    pub goes_back: bool,
}

pub struct Frame<'local> {
    pub root: LinearLayout<'local>,
    pub header: LinearLayout<'local>,
    pub title: TextView<'local>,
    /// A line below the title, for buttons that would leave it no room. It scrolls sideways, and
    /// is hidden. Say with [`Host::set_under`] that it is shown.
    pub under: HorizontalScrollView<'local>,
    /// About something that goes on behind this screen. A tap leads to it. See
    /// [`Host::show_line`].
    pub line: Button<'local>,
    /// Reports clicks on this screen's controls.
    pub click: ButtonListener<'local>,
    pub back: Back,
}

impl<'local> Frame<'local> {
    pub fn new(
        env: &mut Env<'local>,
        host: &Host,
        screen: jint,
        heading: &Heading,
        background: Color,
    ) -> Result<Self> {
        let context: &Context = host.activity.as_ref();
        let click = ButtonListener::new(env, host.id, screen)?;
        let root = LinearLayout::new(env, context)?;
        root.set_orientation(env, VERTICAL)?;
        let view: &View = root.as_ref();
        // Android calls it before the first frame, and whenever the keyboard moves.
        let insets = InsetsListener::new(env, host.id, screen)?;
        view.set_on_apply_window_insets_listener(env, &insets)?;
        view.set_background_color(env, argb(background))?;
        let pane = env.new_string(heading.title)?;
        view.set_accessibility_pane_title(env, &pane)?;
        let (header, title) = header(env, &host.style, context, heading, &click)?;
        // Both give way together to a keyboard. See `fit`.
        let top = LinearLayout::new(env, context)?;
        top.set_orientation(env, VERTICAL)?;
        add(env, &top, &header, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let under = HorizontalScrollView::new(env, context)?;
        show_if(env, under.as_ref(), false)?;
        add(env, &top, &under, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let fill = Some(host.style.palette.accent);
        let line = host
            .style
            .button(env, context, LINE_BUTTON, "", fill, &click)?;
        let text: &TextView = line.as_ref();
        text.set_max_lines(env, 1)?;
        let end = TruncateAt::end(env)?;
        text.set_ellipsize(env, &end)?;
        show_if(env, line.as_ref(), false)?;
        add(env, &top, &line, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        add(env, &root, &top, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let back = Back::new(env, host.id, screen)?;
        back.take(env, host, heading.goes_back)?;
        Ok(Self {
            root,
            header,
            title,
            under,
            line,
            click,
            back,
        })
    }
}

/// Keeps `root` clear of the system bars, the display cutout and the keyboard.
pub fn fit(
    env: &mut Env,
    host: &Host,
    root: &View,
    room: jint,
    insets: &WindowInsets,
) -> Result<()> {
    let (bars, keyboard) = older::edges(env, insets)?;
    host.set_keyboard(keyboard > bars.bottom);
    host.set_bars(env, bars)?;
    let height = older::window_height(env, &host.activity)?;
    let edges = insets::padding(bars, keyboard, height, room);
    root.set_padding(env, edges.left, edges.top, edges.right, edges.bottom)?;
    let top = env
        .new_cast_local_ref::<ViewGroup>(root)?
        .get_child_at(env, 0)?;
    // The title is a bar of the same height, and the line under it is one control.
    let mut needed = room + host.style.bar();
    for has_more in [host.has_line(), host.has_under()] {
        if has_more {
            needed += host.style.px(TARGET);
        }
    }
    let fits = insets::title_fits(edges, bars, height, needed);
    show_if(env, &top, fits)
}

/// The title with the note under it. That fits in the height of the buttons beside
/// it, so the note takes no room from the rest of the screen.
fn header<'local>(
    env: &mut Env<'local>,
    style: &Style,
    context: &Context,
    content: &Heading,
    click: &ButtonListener,
) -> Result<(LinearLayout<'local>, TextView<'local>)> {
    let header = LinearLayout::new(env, context)?;
    header.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
    style.pad(env, header.as_ref(), 2, 1)?;
    if content.goes_back {
        // Back is where the line begins.
        let arrow = if style.right_to_left { "→" } else { "←" };
        let back = style.button(env, context, BACK_BUTTON, arrow, None, click)?;
        name(env, back.as_ref(), "Back")?;
        add(env, &header, &back, style.px(TARGET), WRAP_CONTENT, 0.)?;
    }
    let palette = style.palette;
    let heading = style.text(env, context, Size::Sub, palette.text, &style.display)?;
    heading.set_max_lines(env, 2)?;
    let end = TruncateAt::end(env)?;
    heading.set_ellipsize(env, &end)?;
    set_text(env, &heading, content.title)?;
    let view: &View = heading.as_ref();
    view.set_accessibility_heading(env, true)?;
    let titles = LinearLayout::new(env, context)?;
    titles.set_orientation(env, VERTICAL)?;
    style.pad(env, titles.as_ref(), 2, 0)?;
    add(env, &titles, &heading, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    if let Some((note, spoken)) = content.note {
        let text = style.text(env, context, Size::Tiny, palette.text_muted, &style.body)?;
        set_text(env, &text, note)?;
        name(env, text.as_ref(), spoken)?;
        add(env, &titles, &text, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    }
    add(env, &header, &titles, 0, WRAP_CONTENT, 1.)?;
    Ok((header, heading))
}
