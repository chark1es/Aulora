//! One host for each activity, all on Android's main thread. It shows one screen at a
//! time, and is dropped with its activity, and with it every reference to a view.
//!
//! Changing a view can call straight back into Rust (attaching an adapter asks for
//! its size, and setting text reports a change), so no `RefCell` stays borrowed
//! across a call to Android.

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
    Screen,
    android::Activity,
    diagnostics, older,
    registry::{Numbered, Registry},
    widgets::Style,
};

thread_local! {
    static HOSTS: RefCell<Registry<Host>> = RefCell::default();
}

pub struct Host {
    /// Never used again, even by an activity that takes over from this one.
    pub id: jlong,
    pub activity: Global<Activity<'static>>,
    pub style: Style,
    number: Cell<jint>,
    /// Whether a keyboard covers part of the window.
    keyboard: Cell<bool>,
    /// Whether the screen has something to go back to.
    goes_back: Cell<bool>,
    /// Whether there is a line under the title.
    line: Cell<bool>,
    shown: RefCell<Option<Rc<dyn Screen>>>,
}

impl Numbered for Host {
    fn screen(&self) -> i32 {
        self.number.get()
    }
}

impl Host {
    /// For an activity that starts. Its callbacks can name it by `id` from now on.
    pub fn open(env: &mut Env, id: jlong, activity: &Activity) -> Result<Rc<Self>> {
        diagnostics::count(|counts| &counts.sessions);
        // Before Android 15 the window would make room for the bars by itself.
        let window = activity.get_window(env)?;
        older::use_whole_window(env, &window)?;
        let host = Rc::new(Self {
            id,
            style: Style::load(env, activity)?,
            activity: env.new_global_ref(activity)?,
            number: Cell::new(0),
            keyboard: Cell::new(false),
            goes_back: Cell::new(false),
            line: Cell::new(false),
            shown: RefCell::default(),
        });
        HOSTS.with_borrow_mut(|hosts| hosts.insert(id, host.clone()));
        Ok(host)
    }

    /// For an activity that ends. Dropping the last reference afterwards releases the
    /// activity, even if closing the screen failed.
    pub fn end(&self, env: &mut Env) -> Result<()> {
        let closed = self.close(env);
        let host = HOSTS.with_borrow_mut(|hosts| hosts.remove(self.id));
        // Not while the registry is borrowed, because this can call Android.
        drop(host);
        closed
    }

    /// Replaces what the activity shows. `build` gets the number that the new
    /// screen's listeners carry.
    pub fn show(
        &self,
        env: &mut Env,
        build: impl FnOnce(&mut Env, jint) -> Result<Rc<dyn Screen>>,
    ) -> Result<()> {
        self.close(env)?;
        // Callbacks from the last screen are stale from here on.
        let number = self.number.get() + 1;
        self.number.set(number);
        self.line.set(false);
        let screen = build(env, number)?;
        self.shown.replace(Some(screen.clone()));
        screen.fill(env, self)?;
        self.activity.set_content_view(env, screen.root())
    }

    pub(crate) fn set_goes_back(&self, wanted: bool) {
        self.goes_back.set(wanted);
    }

    /// Back, as Android asks an activity for it before Android 13. Without anything to go
    /// back to, the app leaves the screen and stays as it is, as in newer versions.
    pub fn go_back(&self, env: &mut Env) -> Result<()> {
        match self.shown() {
            Some(shown) if self.goes_back.get() => {
                diagnostics::count(|counts| &counts.back_taken);
                shown.back(env, self)
            }
            _ => self.activity.move_task_to_back(env, true).map(drop),
        }
    }

    /// Shows one line under the title of the screen, whichever it is, or takes it away. The
    /// next screen begins without. A tap on it reaches [`Screen::line_pressed`].
    pub fn show_line(&self, env: &mut Env, words: Option<&str>) -> Result<()> {
        let shown = self.shown();
        let Some(base) = shown.as_ref().and_then(|shown| shown.base()) else {
            return Ok(());
        };
        self.line.set(words.is_some());
        base.show_line(env, words)
    }

    pub(crate) fn has_line(&self) -> bool {
        self.line.get()
    }

    pub(crate) fn set_keyboard(&self, open: bool) {
        self.keyboard.set(open);
    }

    pub fn has_keyboard(&self) -> bool {
        self.keyboard.get()
    }

    /// Whether Android opens the keyboard by itself once the window has the focus, for
    /// an activity that takes over from one where it was open. Asking for it before then
    /// does nothing.
    pub fn open_keyboard_at_start(&self, env: &mut Env, open: bool) -> Result<()> {
        // Values of `WindowManager.LayoutParams`.
        const ADJUST_RESIZE: jint = 0x10;
        const STATE_UNCHANGED: jint = 1;
        const STATE_ALWAYS_VISIBLE: jint = 5;
        let state = if open {
            STATE_ALWAYS_VISIBLE
        } else {
            STATE_UNCHANGED
        };
        let window = self.activity.get_window(env)?;
        window.set_soft_input_mode(env, ADJUST_RESIZE | state)
    }

    /// Lets go of the views. What they call back meanwhile finds no screen.
    fn close(&self, env: &mut Env) -> Result<()> {
        let old = self.shown.take();
        match old {
            Some(old) => old.close(env, self),
            None => Ok(()),
        }
    }

    fn shown(&self) -> Option<Rc<dyn Screen>> {
        self.shown.borrow().clone()
    }

    /// Text fields own their text while someone types. Has the screen read it into
    /// its state, before anything that uses it or removes the fields.
    pub fn collect(&self, env: &mut Env) -> Result<()> {
        match self.shown() {
            Some(shown) => shown.collect(env, self),
            None => Ok(()),
        }
    }

    /// A finished activity can stop after its replacement has started.
    pub fn is_newest(&self) -> bool {
        HOSTS.with_borrow(|hosts| hosts.is_newest(self.id))
    }

    /// Tells the screen that something changed that it shows.
    pub fn refresh(&self, env: &mut Env) -> Result<()> {
        match self.shown() {
            Some(shown) => shown.refresh(env, self),
            None => Ok(()),
        }
    }

    /// Tells every screen that something changed that isn't part of any, such as a
    /// service.
    pub fn refresh_all(env: &mut Env) -> Result<()> {
        for host in HOSTS.with_borrow(Registry::all) {
            if let Some(shown) = host.shown() {
                shown.refresh(env, &host)?;
            }
        }
        Ok(())
    }

    /// Numbers for `adb shell dumpsys activity`, on one line. `more` goes at the end.
    pub fn report(&self, more: impl IntoIterator<Item = (&'static str, u64)>) -> String {
        let (live, late) = HOSTS.with_borrow(|hosts| (hosts.len(), hosts.late()));
        let rows = self.shown().map_or(0, |shown| shown.rows());
        let mut all = vec![("live", live as u64), ("late", late), ("rows", rows as u64)];
        all.extend(more);
        diagnostics::report(&all)
    }
}

/// Who a callback is for, unless its screen is closed or replaced.
pub(crate) fn current(id: jlong, screen: jint) -> Option<(Rc<Host>, Rc<dyn Screen>)> {
    let host = HOSTS.with_borrow(|hosts| hosts.current(id, screen))?;
    let shown = host.shown();
    if shown.is_none() {
        diagnostics::count(|counts| &counts.closing);
    }
    Some((host, shown?))
}
