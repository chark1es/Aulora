//! One host for each activity, all on Android's main thread. It shows one screen at a
//! time, and is dropped with its activity, and with it every reference to a view.
//!
//! Changing a view can call straight back into Rust (attaching an adapter asks for
//! its size, and setting text reports a change), so no `RefCell` stays borrowed
//! across a call to Android.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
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
    android::{Activity, LayoutParams, View, ViewGroup},
    diagnostics,
    insets::Edges,
    older,
    registry::{Numbered, Registry},
    widgets::{MATCH_PARENT, Style, WRAP_CONTENT, place_of},
};

thread_local! {
    static HOSTS: RefCell<Registry<Host>> = RefCell::default();
}

/// The first of the buttons that lie over a screen. See [`Host::lay_over`].
pub const OVER_BUTTON: jint = 10;
/// Screens don't use these numbers.
pub(crate) const OVER_BUTTONS: Range<jint> = OVER_BUTTON..OVER_BUTTON + 10;

type Press = Rc<dyn Fn(&mut Env, jint) -> Result<()>>;

/// Something that lies over the screen, at its top.
struct Over {
    view: Global<View<'static>>,
    press: Press,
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
    /// Whether the buttons of the title stand in a line of their own.
    under: Cell<bool>,
    /// What the system's bars take from the window.
    bars: Cell<Edges>,
    over: RefCell<Option<Over>>,
    shown: RefCell<Option<Rc<dyn Screen>>>,
    /// Somebody presses something or goes back, right now.
    by_hand: Cell<bool>,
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
            under: Cell::new(false),
            bars: Cell::default(),
            over: RefCell::default(),
            shown: RefCell::default(),
            by_hand: Cell::new(false),
        });
        HOSTS.with_borrow_mut(|hosts| hosts.insert(id, host.clone()));
        Ok(host)
    }

    /// For an activity that ends. Dropping the last reference afterwards releases the
    /// activity, even if closing the screen failed.
    pub fn end(&self, env: &mut Env) -> Result<()> {
        let closed = self.close(env);
        drop(self.over.take());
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
        self.under.set(false);
        // Android takes it away together with the old screen.
        drop(self.over.take());
        let screen = build(env, number)?;
        self.shown.replace(Some(screen.clone()));
        screen.fill(env, self)?;
        self.activity.set_content_view(env, screen.root())?;
        // Another app can lay a window over this one that lets touches through, so that somebody
        // presses what they don't see. This is around everything, also what lies over the screen.
        let window = self.activity.get_window(env)?.get_decor_view(env)?;
        window.set_filter_touches_when_obscured(env, true)
    }

    /// For a screen that shows [`Frame::under`](crate::widgets::Frame::under), or hides it.
    pub fn set_under(&self, shown: bool) {
        self.under.set(shown);
    }

    pub(crate) fn has_under(&self) -> bool {
        self.under.get()
    }

    /// The number that listeners of the screen carry, whichever it is.
    pub fn number(&self) -> jint {
        self.number.get()
    }

    /// Lays `view` over the top of the screen, in place of what was there. It goes with the
    /// screen. `press` hears of its buttons, which have the numbers from [`OVER_BUTTON`] on, and
    /// whose listeners carry [`Host::number`].
    pub fn lay_over(
        &self,
        env: &mut Env,
        view: &View,
        press: impl Fn(&mut Env, jint) -> Result<()> + 'static,
    ) -> Result<()> {
        self.clear_over(env)?;
        keep_clear(env, view, self.bars.get())?;
        let layout = LayoutParams::new(env, MATCH_PARENT, WRAP_CONTENT)?;
        self.activity.add_content_view(env, view, &layout)?;
        let over = Over {
            view: env.new_global_ref(view)?,
            press: Rc::new(press),
        };
        let old = self.over.replace(Some(over));
        drop(old);
        Ok(())
    }

    /// From where to where it reaches, from the top of the window. Nothing if nothing lies there,
    /// or nobody can see it yet.
    pub fn over_place(&self, env: &mut Env) -> Result<Option<(jint, jint)>> {
        let view = match self.over.borrow().as_ref() {
            Some(over) => env.new_local_ref(&over.view)?,
            None => return Ok(None),
        };
        let height = view.get_height(env)?;
        let (_, top) = place_of(env, &view)?;
        Ok((height > 0).then_some((top, top + height)))
    }

    /// Does what somebody has just asked for. The callbacks of buttons do it by themselves.
    pub fn act<T>(&self, act: impl FnOnce() -> Result<T>) -> Result<T> {
        let was = self.by_hand.replace(true);
        let done = act();
        self.by_hand.set(was);
        done
    }

    /// Whether what happens now comes from that. Otherwise a screen changes by itself.
    pub fn is_by_hand(&self) -> bool {
        self.by_hand.get()
    }

    pub fn clear_over(&self, env: &mut Env) -> Result<()> {
        // A value of `android.R.id`.
        const CONTENT: jint = 0x0102_0002;
        let Some(over) = self.over.take() else {
            return Ok(());
        };
        let content = self.activity.find_view_by_id(env, CONTENT)?;
        let content = env.cast_local::<ViewGroup>(content)?;
        content.remove_view(env, &over.view)
    }

    pub(crate) fn press_over(&self, env: &mut Env, button: jint) -> Result<()> {
        // It can take itself away, so nothing is borrowed then.
        let press = self.over.borrow().as_ref().map(|over| over.press.clone());
        match press {
            Some(press) => press(env, button),
            None => Ok(()),
        }
    }

    pub(crate) fn set_bars(&self, env: &mut Env, bars: Edges) -> Result<()> {
        self.bars.set(bars);
        let view = match self.over.borrow().as_ref() {
            Some(over) => env.new_local_ref(&over.view)?,
            None => return Ok(()),
        };
        keep_clear(env, &view, bars)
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
                self.act(|| shown.back(env, self))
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

/// The bottom doesn't matter to what lies at the top.
fn keep_clear(env: &mut Env, view: &View, bars: Edges) -> Result<()> {
    view.set_padding(env, bars.left, bars.top, bars.right, 0)
}
