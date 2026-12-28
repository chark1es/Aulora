//! What one activity shows and where it is kept. Its screens share it, and nothing in
//! it refers to a view.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use aulora_ui_android::Host;
use jni::sys::jlong;

use crate::model::{Model, saved::Store};

pub struct State {
    pub model: RefCell<Model>,
    store: Store,
}

impl State {
    pub fn new(model: Model, store: Store) -> Self {
        Self {
            model: RefCell::new(model),
            store,
        }
    }

    /// Writes the chat to its file, as the model has it. If that fails, the next
    /// time tries again.
    pub fn keep(&self) {
        self.store.save(&self.model.borrow().chat.chat);
    }

    /// Whether the file may hold something that this couldn't read.
    pub fn unread(&self) -> bool {
        self.store.unread()
    }
}

/// An activity's views and its state.
#[derive(Clone)]
pub struct Session {
    pub host: Rc<Host>,
    pub state: Rc<State>,
}

thread_local! {
    /// By the number that an activity gave itself. Android calls on one thread only.
    static SESSIONS: RefCell<HashMap<jlong, Session>> = RefCell::default();
}

pub fn insert(session: Session) {
    SESSIONS.with_borrow_mut(|sessions| sessions.insert(session.host.id, session));
}

pub fn get(id: jlong) -> Option<Session> {
    SESSIONS.with_borrow(|sessions| sessions.get(&id).cloned())
}

/// The caller drops it after this returns, because that can call Android.
pub fn remove(id: jlong) -> Option<Session> {
    SESSIONS.with_borrow_mut(|sessions| sessions.remove(&id))
}
