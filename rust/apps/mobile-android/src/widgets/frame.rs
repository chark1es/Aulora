//! What every screen starts from: a column with a header.

use aulora_tokens::{Color, Size};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use super::*;
use crate::session::Session;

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
        // Pads for the system bars, display cutout and keyboard.
        view.set_fits_system_windows(env, true)?;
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
