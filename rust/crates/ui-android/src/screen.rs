//! What a screen answers. An app writes one type for each of its screens, which holds
//! the state that it shows.

use std::cell::RefCell;

use jni::{
    Env,
    errors::Result,
    objects::JObject,
    refs::Global,
    sys::{jfloat, jint, jlong},
};

use crate::{
    Host,
    android::{Button, ClipData, OnApplyWindowInsetsListener, View, ViewGroup},
    diagnostics::Alive,
    widgets::{Back, Frame, Style, empty_row, set_text, show_if},
};

/// Who gets a touch on a list, once its screen has seen it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goes {
    /// The rows, with everything in them.
    ToRows,
    /// The rows, but no link in their texts.
    PastLinks,
    /// Nobody. The rows get nothing more of it.
    Nowhere,
}

/// Android's callbacks, for the screen whose views they come from. The defaults suit
/// a screen without the control in question.
pub trait Screen {
    /// The whole screen, which moves with a back gesture.
    fn root(&self) -> &View<'static>;

    /// For a screen that can have a line under its title. See [`Host::show_line`].
    fn base(&self) -> Option<&Base> {
        None
    }

    /// Someone tapped that line.
    fn line_pressed(&self, _: &mut Env, _: &Host) -> Result<()> {
        Ok(())
    }

    /// What has to stay above a keyboard, in pixels: a text field with its padding. If it
    /// changes, call `request_apply_insets` on the root.
    fn room(&self, style: &Style) -> jint {
        style.bar()
    }

    /// Runs once this is the current screen, and before it is visible.
    fn fill(&self, _: &mut Env, _: &Host) -> Result<()> {
        Ok(())
    }

    /// Reads what someone typed into the state.
    fn collect(&self, _: &mut Env, _: &Host) -> Result<()> {
        Ok(())
    }

    /// Unregisters every listener that outlives the views. See [`Base::close`].
    fn close(&self, env: &mut Env, host: &Host) -> Result<()>;

    fn back(&self, env: &mut Env, host: &Host) -> Result<()>;

    /// `id` is the control's own number.
    fn click(&self, env: &mut Env, host: &Host, id: jint, view: &View) -> Result<()>;

    /// True if it did something, which Android confirms with a vibration.
    fn hold(&self, _: &mut Env, _: &Host, _: &View) -> Result<bool> {
        Ok(false)
    }

    fn text_changed(&self, _: &mut Env, _: &Host, _: String) -> Result<()> {
        Ok(())
    }

    /// Somebody pasted or dropped this into a [`Style::message_field`], or chose a picture on
    /// their keyboard. A keyboard asks only once what the field takes, so this can also come
    /// while nobody may add files.
    /// False if it is words, with which Android does what it always does. The app may read the
    /// files at least as long as `leave` is there, which can be null.
    fn handed(&self, _: &mut Env, _: &ClipData, _: &JObject) -> Result<bool> {
        Ok(false)
    }

    fn rows(&self) -> usize {
        0
    }

    /// Stays the row's own while others come and go.
    fn row_id(&self, _: usize) -> jlong {
        0
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        _: &Host,
        parent: &ViewGroup,
    ) -> Result<View<'local>> {
        empty_row(env, parent)
    }

    fn fill_row(&self, _: &mut Env, _: &Host, _: &View, _: usize) -> Result<()> {
        Ok(())
    }

    fn row_leaves(&self, _: &mut Env, _: jlong, _: &View) -> Result<()> {
        Ok(())
    }

    fn scroll_state(&self, _: &mut Env, _: jint) -> Result<()> {
        Ok(())
    }

    fn scrolled(&self, _: &mut Env) -> Result<()> {
        Ok(())
    }

    /// A finger on a list that asked for this, with [`List::watch_touches`], or on a [`Page`].
    /// `action` is a value of `MotionEvent.ACTION_*`, and the place is in pixels.
    ///
    /// [`List::watch_touches`]: crate::widgets::List::watch_touches
    /// [`Page`]: crate::widgets::Page
    fn touched(&self, _: &mut Env, _: &Host, _: jint, _: (jfloat, jfloat)) -> Result<Goes> {
        Ok(Goes::ToRows)
    }

    /// The rest of a touch on a list that the screen has taken with [`Goes::Nowhere`], also where
    /// the finger is beside the list by now.
    fn follows(&self, _: &mut Env, _: &Host, _: jint, _: (jfloat, jfloat)) -> Result<()> {
        Ok(())
    }

    /// Everything on a [`Page`](crate::widgets::Page) is further down now, by this many pixels.
    fn page_scrolled(&self, _: &mut Env, _: jint) -> Result<()> {
        Ok(())
    }

    fn laid_out(&self, _: &mut Env, _: &Host) -> Result<()> {
        Ok(())
    }

    /// What a callback put off until the views could change.
    fn later(&self, _: &mut Env) -> Result<()> {
        Ok(())
    }

    /// See [`Host::refresh_all`].
    fn refresh(&self, _: &mut Env, _: &Host) -> Result<()> {
        Ok(())
    }
}

/// What every screen keeps, whatever is on it.
pub struct Base {
    pub root: Global<View<'static>>,
    pub back: Back,
    line: Global<Button<'static>>,
    /// What it says now. Setting the same text again would lay out the whole screen.
    words: RefCell<Option<String>>,
    _alive: Alive,
}

impl Base {
    pub fn new(env: &mut Env, frame: Frame) -> Result<Self> {
        let root: &View = frame.root.as_ref();
        Ok(Self {
            root: env.new_global_ref(root)?,
            back: frame.back,
            line: env.new_global_ref(&frame.line)?,
            words: RefCell::new(None),
            _alive: Alive::new(),
        })
    }

    pub(crate) fn show_line(&self, env: &mut Env, words: Option<&str>) -> Result<()> {
        if self.words.borrow().as_deref() == words {
            return Ok(());
        }
        let was_there = self.words.replace(words.map(str::to_owned)).is_some();
        if let Some(words) = words {
            set_text(env, self.line.as_ref(), words)?;
        }
        show_if(env, self.line.as_ref(), words.is_some())?;
        if was_there != words.is_some() {
            // It takes room from a screen with a keyboard.
            self.root.request_apply_insets(env)?;
        }
        Ok(())
    }

    /// Nothing may call back once the screen is closed.
    pub fn close(&self, env: &mut Env, host: &Host) -> Result<()> {
        self.back.take(env, host, false)?;
        self.root
            .set_on_apply_window_insets_listener(env, OnApplyWindowInsetsListener::null())
    }
}
