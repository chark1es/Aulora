//! What every screen starts from: a column with a header.

use aulora_tokens::{Color, Size};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::*;
use crate::{
    model::insets::{self, Edges},
    session::Session,
};

/// The Back button in the header. Screens number their own controls from 100.
pub const BACK_BUTTON: jint = 1;

const OFFLINE: &str = "Offline";
/// What TalkBack reads for it.
const OFFLINE_SPOKEN: &str = "Offline preview. Messages stay on this device.";

pub struct Frame<'local> {
    pub root: LinearLayout<'local>,
    pub header: LinearLayout<'local>,
    /// Reports clicks on this screen's controls.
    pub click: ButtonListener<'local>,
    pub back: Back,
}

impl<'local> Frame<'local> {
    /// `title` is shown, and read out when the screen opens.
    pub fn new(
        env: &mut Env<'local>,
        session: &Session,
        screen: jint,
        title: &str,
        background: Color,
        goes_back: bool,
    ) -> Result<Self> {
        let context: &Context = session.activity.as_ref();
        let click = ButtonListener::new(env, session.id, screen)?;
        let root = LinearLayout::new(env, context)?;
        root.set_orientation(env, VERTICAL)?;
        let view: &View = root.as_ref();
        // Android calls it before the first frame, and whenever the keyboard moves.
        let insets = InsetsListener::new(env, session.id, screen)?;
        view.set_on_apply_window_insets_listener(env, &insets)?;
        view.set_background_color(env, argb(background))?;
        let pane = env.new_string(title)?;
        view.set_accessibility_pane_title(env, &pane)?;
        let header = header(env, &session.style, context, title, goes_back, &click)?;
        add(env, &root, &header, MATCH_PARENT, WRAP_CONTENT, 0.)?;
        let back = Back::new(env, session.id, screen)?;
        back.take(env, session, goes_back)?;
        Ok(Self {
            root,
            header,
            click,
            back,
        })
    }

    pub fn hold(&self, env: &mut Env) -> Result<Global<View<'static>>> {
        let root: &View = self.root.as_ref();
        env.new_global_ref(root)
    }
}

/// Keeps `root` clear of the system bars, the display cutout and the keyboard.
pub fn fit(env: &mut Env, session: &Session, root: &View, insets: &WindowInsets) -> Result<()> {
    // Values of `WindowInsets.Type`: status, navigation and caption bars, the
    // keyboard, and the cutout.
    const BARS: jint = 0x1 | 0x2 | 0x4 | 0x80;
    const KEYBOARD: jint = 0x8;
    /// What a screen always keeps, in dp: a message field, and the reply above it.
    const ROOM: f32 = 120.;
    /// The same with the title.
    const ROOM_WITH_TITLE: f32 = 160.;
    let bars = insets.get_insets(env, BARS)?;
    let bars = Edges {
        left: bars.left(env)?,
        top: bars.top(env)?,
        right: bars.right(env)?,
        bottom: bars.bottom(env)?,
    };
    let keyboard = insets.get_insets(env, KEYBOARD)?.bottom(env)?;
    let height = session
        .activity
        .get_window_manager(env)?
        .get_current_window_metrics(env)?
        .get_bounds(env)?
        .height(env)?;
    let edges = insets::padding(bars, keyboard, height, session.style.px(ROOM));
    root.set_padding(env, edges.left, edges.top, edges.right, edges.bottom)?;
    let header = env
        .new_cast_local_ref::<ViewGroup>(root)?
        .get_child_at(env, 0)?;
    let needed = session.style.px(ROOM_WITH_TITLE);
    let fits = insets::title_fits(edges, bars, height, needed);
    show_if(env, &header, fits)
}

/// The title with the offline cue under it. That fits in the height of the
/// buttons beside it, so the cue takes no room from the conversation.
fn header<'local>(
    env: &mut Env<'local>,
    style: &Style,
    context: &Context,
    title: &str,
    goes_back: bool,
    click: &ButtonListener,
) -> Result<LinearLayout<'local>> {
    let header = LinearLayout::new(env, context)?;
    header.set_gravity(env, GRAVITY_CENTER_VERTICAL)?;
    style.pad(env, header.as_ref(), 2, 1)?;
    if goes_back {
        let back = style.button(env, context, BACK_BUTTON, "←", None, click)?;
        name(env, back.as_ref(), "Back")?;
        add(env, &header, &back, style.px(TARGET), WRAP_CONTENT, 0.)?;
    }
    let palette = style.palette;
    let heading = style.text(env, context, Size::Sub, palette.text, &style.display)?;
    heading.set_max_lines(env, 2)?;
    let end = TruncateAt::end(env)?;
    heading.set_ellipsize(env, &end)?;
    set_text(env, &heading, title)?;
    let view: &View = heading.as_ref();
    view.set_accessibility_heading(env, true)?;
    let offline = style.text(env, context, Size::Tiny, palette.text_muted, &style.body)?;
    set_text(env, &offline, OFFLINE)?;
    name(env, offline.as_ref(), OFFLINE_SPOKEN)?;
    let titles = LinearLayout::new(env, context)?;
    titles.set_orientation(env, VERTICAL)?;
    style.pad(env, titles.as_ref(), 2, 0)?;
    add(env, &titles, &heading, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    add(env, &titles, &offline, MATCH_PARENT, WRAP_CONTENT, 0.)?;
    add(env, &header, &titles, 0, WRAP_CONTENT, 1.)?;
    Ok(header)
}
