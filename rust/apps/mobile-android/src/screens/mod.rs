//! One file for each screen. A screen draws part of the model and says what its
//! controls do. To add one, write its file, then name it in `open` and in
//! [`Route`](crate::model::Route).

mod audio;
mod conversation;
mod directory;
mod rows;

use std::rc::Rc;

use jni::{
    Env,
    errors::Result,
    refs::Reference as _,
    sys::{jint, jlong},
};

use crate::{
    android::{OnApplyWindowInsetsListener, RowHolder, View, ViewGroup},
    diagnostics::Alive,
    model::Route,
    session::Session,
    widgets::Frame,
};

pub use rows::empty as empty_row;

/// Android's callbacks, for the screen whose views they come from. The defaults
/// suit a screen without the control in question.
pub trait Screen {
    /// The whole screen, which moves with a back gesture.
    fn root(&self) -> &View<'static>;

    /// Runs once this is the current screen, and before it is visible.
    fn fill(&self, _: &mut Env, _: &Session) -> Result<()> {
        Ok(())
    }

    /// Reads what someone typed into the model.
    fn collect(&self, _: &mut Env, _: &Session) -> Result<()> {
        Ok(())
    }

    /// Unregisters every listener that outlives the views.
    fn close(&self, env: &mut Env, session: &Session) -> Result<()>;

    fn back(&self, env: &mut Env, session: &Session) -> Result<()>;

    fn click(&self, env: &mut Env, session: &Session, id: jint, view: &View) -> Result<()>;

    /// True if it did something, which Android confirms with a vibration.
    fn hold(&self, _: &mut Env, _: &Session, _: &View) -> Result<bool> {
        Ok(false)
    }

    fn text_changed(&self, _: &mut Env, _: &Session, _: String) -> Result<()> {
        Ok(())
    }

    fn rows(&self, _: &Session) -> usize {
        0
    }

    fn row_id(&self, _: &Session, _: usize) -> jlong {
        0
    }

    fn new_row<'local>(
        &self,
        env: &mut Env<'local>,
        _: &Session,
        parent: &ViewGroup,
    ) -> Result<View<'local>> {
        empty_row(env, parent)
    }

    fn fill_row(&self, _: &mut Env, _: &Session, _: &View, _: usize) -> Result<()> {
        Ok(())
    }

    fn row_leaves(&self, _: &mut Env, _: jlong, _: &View) -> Result<()> {
        Ok(())
    }

    fn scroll_state(&self, _: &mut Env, _: jint) -> Result<()> {
        Ok(())
    }

    fn scrolled(&self, _: &mut Env, _: &Session) -> Result<()> {
        Ok(())
    }

    fn laid_out(&self, _: &mut Env, _: &Session) -> Result<()> {
        Ok(())
    }

    /// What a callback put off until the views could change.
    fn later(&self, _: &mut Env, _: &Session) -> Result<()> {
        Ok(())
    }

    /// The audio started, paused, ended, or moved to another output.
    fn audio_changed(&self, _: &mut Env, _: &Session) -> Result<()> {
        Ok(())
    }
}

/// What every screen keeps, whatever is on it.
struct Base {
    root: jni::refs::Global<View<'static>>,
    back: crate::widgets::Back,
    _alive: Alive,
}

impl Base {
    fn new(env: &mut Env, frame: Frame) -> Result<Self> {
        Ok(Self {
            root: frame.hold(env)?,
            back: frame.back,
            _alive: Alive::new(),
        })
    }
}

impl Base {
    /// Nothing may call back once the screen is closed.
    fn close(&self, env: &mut Env, session: &Session) -> Result<()> {
        self.back.take(env, session, false)?;
        self.root
            .set_on_apply_window_insets_listener(env, OnApplyWindowInsetsListener::null())
    }
}

/// Replaces the content with whatever the model says is open.
pub fn show(env: &mut Env, session: &Session) -> Result<()> {
    session.close(env)?;
    let number = session.next_screen();
    let route = session.model.borrow().route();
    let screen: Rc<dyn Screen> = match route {
        Route::Directory => Rc::new(directory::Directory::new(env, session, number)?),
        Route::Conversation => Rc::new(conversation::Conversation::new(env, session, number)?),
        Route::Audio => Rc::new(audio::Audio::new(env, session, number)?),
    };
    session.present(screen.clone());
    screen.fill(env, session)?;
    session.activity.set_content_view(env, screen.root())
}

/// Wraps a row for the list.
pub fn holder<'local>(
    env: &mut Env<'local>,
    session: jlong,
    screen: jint,
    row: &View,
) -> Result<RowHolder<'local>> {
    RowHolder::new(env, session, screen, row)
}
