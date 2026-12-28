//! One session for each activity, all on Android's main thread. A session is
//! dropped with its activity, and with it every reference to a view.
//!
//! Changing a view can call straight back into Rust (attaching an adapter asks
//! for its size, and setting text reports a change), so no `RefCell` stays
//! borrowed across a call to Android.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use crate::{
    android::Activity,
    model::{Model, saved::Store},
    registry::{Numbered, Registry},
    screens::Screen,
    widgets::Style,
};

thread_local! {
    static SESSIONS: RefCell<Registry<Session>> = RefCell::default();
}

pub struct Session {
    pub id: jlong,
    pub activity: Global<Activity<'static>>,
    pub style: Style,
    pub model: RefCell<Model>,
    pub store: Store,
    screen: Cell<jint>,
    shown: RefCell<Option<Rc<dyn Screen>>>,
}

impl Numbered for Session {
    fn screen(&self) -> i32 {
        self.screen.get()
    }
}

impl Session {
    pub fn new(
        id: jlong,
        activity: Global<Activity<'static>>,
        style: Style,
        model: Model,
        store: Store,
    ) -> Self {
        Self {
            id,
            activity,
            style,
            model: RefCell::new(model),
            store,
            screen: Cell::new(0),
            shown: RefCell::default(),
        }
    }

    pub fn shown(&self) -> Option<Rc<dyn Screen>> {
        self.shown.borrow().clone()
    }

    pub fn present(&self, screen: Rc<dyn Screen>) {
        self.shown.replace(Some(screen));
    }

    /// The number for the next screen. Callbacks from the last one are stale now.
    pub fn next_screen(&self) -> jint {
        let next = self.screen.get() + 1;
        self.screen.set(next);
        next
    }

    /// Lets go of the views. What they call back meanwhile finds no screen.
    pub fn close(&self, env: &mut Env) -> Result<()> {
        let old = self.shown.take();
        match old {
            Some(old) => old.close(env, self),
            None => Ok(()),
        }
    }

    /// Writes the chat to its file, as the model has it. If that fails, the next
    /// time tries again.
    pub fn keep(&self) {
        self.store.save(&self.model.borrow().chat.chat);
    }

    /// Text fields own their text while someone types. Reads it into the model,
    /// before anything that uses it or removes the fields.
    pub fn collect(&self, env: &mut Env) -> Result<()> {
        match self.shown() {
            Some(shown) => shown.collect(env, self),
            None => Ok(()),
        }
    }
}

pub fn insert(session: Rc<Session>) {
    let id = session.id;
    SESSIONS.with_borrow_mut(|sessions| sessions.insert(id, session));
}

/// The caller drops it after this returns, because that calls Android.
pub fn remove(id: jlong) -> Option<Rc<Session>> {
    SESSIONS.with_borrow_mut(|sessions| sessions.remove(id))
}

pub fn get(id: jlong) -> Option<Rc<Session>> {
    SESSIONS.with_borrow(|sessions| sessions.get(id))
}

pub fn all() -> Vec<Rc<Session>> {
    SESSIONS.with_borrow(Registry::all)
}

pub fn is_newest(id: jlong) -> bool {
    SESSIONS.with_borrow(|sessions| sessions.is_newest(id))
}

/// How many sessions there are, and how many callbacks came too late.
pub fn counts() -> (usize, u64) {
    SESSIONS.with_borrow(|sessions| (sessions.len(), sessions.late()))
}

/// Who a callback is for, unless its screen is closed or replaced.
pub fn current(id: jlong, screen: jint) -> Option<(Rc<Session>, Rc<dyn Screen>)> {
    let session = SESSIONS.with_borrow(|sessions| sessions.current(id, screen))?;
    let shown = session.shown()?;
    Some((session, shown))
}
