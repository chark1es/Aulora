//! The touches on a table whose rows can move by themselves: a line above it comes or goes,
//! somebody writes, or there is a new row. `aulora_screens::aim` decides which row a tap counts
//! for, and this tells it where the rows are and when a finger comes down.
//!
//! The table also keeps its rows while a finger is on it, because UIKit forgets a touch when the
//! rows are loaded again.
use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aulora_screens::aim::{Aim, Came, Meant, Place};
use aulora_screens::view::{Action, Button};
use aulora_ui_uikit::callback::action;
use aulora_ui_uikit::turn;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_foundation::NSInteger;
use objc2_ui_kit::{
    NSIndexPathUIKitAdditions, UIAccessibilityIsSwitchControlRunning,
    UIAccessibilityIsVoiceOverRunning, UIButton, UIControlEvents, UIGestureRecognizer,
    UIGestureRecognizerDelegate, UIGestureRecognizerState, UILongPressGestureRecognizer,
    UITableView, UIView,
};

use crate::app;

/// UIKit chooses a row a moment after the finger is gone, so the rows stay for that long.
const AFTER: u64 = 150;
/// The name of everything above the buttons of a page. No row has it.
const ABOVE: i64 = i64::MIN;

/// What a touch counts for if the rows moved right before it. Without a `tap` it does nothing,
/// such as if that row is gone.
#[derive(Default)]
pub struct Instead {
    pub tap: Option<Action>,
    pub more: Option<Action>,
    /// What a row of emojis has, from its start.
    pub emojis: Vec<String>,
}

/// A screen with such a table, or with buttons that move.
pub trait Aimed: Message + 'static {
    /// Where its rows are now, with [`places`].
    fn stands(&self) -> Vec<Place>;
    /// What the row with this name does, wherever it is.
    fn instead(&self, id: i64) -> Instead;
}

// There is one finger at a time.
thread_local! {
    /// The row that somebody meant, by its name. Nothing while a touch counts for what it hits.
    static INSTEAD: RefCell<Option<(i64, Instead)>> = const { RefCell::new(None) };
    /// Counts the touches.
    static TOUCH: Cell<u64> = const { Cell::new(0) };
    /// When the last one ended, until something is chosen by it.
    static ENDED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// A table has other rows by now, and keeps the old ones for a finger.
    static WAITS: Cell<bool> = const { Cell::new(false) };
    /// Those of all screens that are there.
    static ALL: RefCell<Vec<Weak<Finger>>> = const { RefCell::new(Vec::new()) };
}

/// Something comes or goes above every screen, such as the line about a call.
pub fn everything_moves() {
    let all = ALL.with_borrow_mut(|all| {
        all.retain(|finger| finger.load().is_some());
        all.clone()
    });
    for finger in all {
        if let Some(finger) = finger.load() {
            finger.before();
        }
    }
}

/// What a tap does on something that does `now`: a row, or a part of one that can be tapped by
/// itself. Nobody aimed at a part that has just come there, so the row counts then.
pub fn tap(now: Option<Action>) -> Option<Action> {
    chosen().map_or(now, |instead| instead.tap)
}

/// The same for the button at the end of a row, and for a long press.
pub fn more(now: Option<Action>) -> Option<Action> {
    chosen().map_or(now, |instead| instead.more)
}

/// The same for an emoji. The rows only move up or down, so it is at the same place in its row.
pub fn emoji(at: usize, now: Option<String>) -> Option<String> {
    chosen().map_or(now, |instead| instead.emojis.into_iter().nth(at))
}

/// The row that somebody meant, if it isn't simply the one that they hit.
pub fn meant() -> Option<i64> {
    INSTEAD.with_borrow(|instead| instead.as_ref().map(|(id, _)| *id))
}

/// VoiceOver chooses without any touch, so this only counts once.
fn chosen() -> Option<Instead> {
    // What comes of it is shown at once.
    ENDED.set(None);
    INSTEAD.take().map(|(_, instead)| instead)
}

/// This touch is over, and whatever it chose is chosen.
fn over(touch: u64) {
    if TOUCH.get() == touch {
        INSTEAD.take();
    }
    if WAITS.take() {
        app::draw();
    }
}

/// Where the rows in view of a section are in the window. `name` says which one is at a place.
pub fn places(
    table: &UITableView,
    section: NSInteger,
    name: impl Fn(usize) -> Option<i64>,
) -> Vec<Place> {
    let seen = table.indexPathsForVisibleRows();
    let Some(seen) = seen.filter(|_| table.window().is_some()) else {
        return vec![];
    };
    let own = seen.to_vec().into_iter();
    let own = own.filter(|path| path.section() == section);
    let places = own.filter_map(|path| {
        let id = name(usize::try_from(path.row()).ok()?)?;
        let rect = table.convertRect_toView(table.rectForRowAtIndexPath(&path), None);
        Some(Place {
            id,
            top: rect.origin.y,
            bottom: rect.origin.y + rect.size.height,
        })
    });
    places.collect()
}

/// Buttons that come by themselves to where something else was, such as those of a call that
/// rings. A tap that was for that presses none of them, and doesn't reach what lies below either.
pub struct Fresh {
    came: Cell<Came>,
    /// When the last finger came down on one of them.
    began: Cell<Option<Instant>>,
}

impl Fresh {
    pub fn now() -> Rc<Self> {
        Rc::new(Self {
            came: Cell::new(Came::at(Instant::now())),
            began: Cell::new(None),
        })
    }

    /// Others came in their place.
    pub fn again(&self) {
        self.came.set(Came::at(Instant::now()));
    }

    /// Notes when a finger comes down on this one. Ask [`Fresh::counts`] when it is pressed.
    pub fn watch(self: &Rc<Self>, button: &UIButton, mtm: MainThreadMarker) {
        let own = Rc::clone(self);
        let down = move || own.began.set(Some(Instant::now()));
        button.addAction_forControlEvents(&action("", None, down, mtm), UIControlEvents::TouchDown);
    }

    pub fn counts(&self) -> bool {
        // iOS makes a touch of what somebody chooses with one of these, and they have heard or
        // seen before which button it is.
        let is_read =
            UIAccessibilityIsVoiceOverRunning() || UIAccessibilityIsSwitchControlRunning();
        let began = self.began.take().filter(|_| !is_read);
        self.came.get().counts(began)
    }
}

fn place(id: i64, view: &UIView) -> Place {
    let rect = view.convertRect_toView(view.bounds(), None);
    Place {
        id,
        top: rect.origin.y,
        bottom: rect.origin.y + rect.size.height,
    }
}

/// A button has no name of its own but its words.
fn named(button: &Button) -> i64 {
    let mut hash = DefaultHasher::new();
    button.label.hash(&mut hash);
    hash.finish().cast_signed()
}

/// Where the `buttons` at the end of `page` are, which are as wide as that. Whatever is above them
/// has a place too, such as a text: whoever taps its last line to write there means no button that
/// has just moved up.
pub fn page(page: &UIView, buttons: &[(Button, Retained<UIButton>)]) -> Vec<Place> {
    if page.window().is_none() {
        return vec![];
    }
    let below = buttons
        .iter()
        .map(|(own, button)| place(named(own), button));
    let below: Vec<_> = below.collect();
    let mut above = place(ABOVE, page);
    if let Some(first) = below.first() {
        above.bottom = first.top;
    }
    std::iter::once(above).chain(below).collect()
}

/// What the button with this name does. Nothing while it can't be pressed.
pub fn button(id: i64, buttons: &[(Button, Retained<UIButton>)]) -> Option<Action> {
    let mut all = buttons.iter();
    let own = all.find(|(own, button)| named(own) == id && button.isEnabled());
    own.map(|(own, _)| own.action.clone())
}

struct FingerIvars {
    aim: RefCell<Aim>,
    /// Since when the rows may be elsewhere, and nobody has looked where.
    changed: Cell<Option<Instant>>,
    places: Box<dyn Fn() -> Vec<Place>>,
    instead: Box<dyn Fn(i64) -> Instead>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and no Drop here.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraFinger"]
    #[ivars = FingerIvars]
    struct Finger;

    impl Finger {
        #[unsafe(method(touched:))]
        fn touched(&self, touch: &UIGestureRecognizer) {
            match state(touch) {
                UIGestureRecognizerState::Began => {
                    let height = touch.locationInView(None).y;
                    self.look();
                    let meant = {
                        let mut aim = self.ivars().aim.borrow_mut();
                        aim.touched(height, Instant::now());
                        aim.take()
                    };
                    TOUCH.set(TOUCH.get() + 1);
                    ENDED.set(None);
                    INSTEAD.set(match meant {
                        Meant::Now => None,
                        Meant::Row(id) => Some((id, (self.ivars().instead)(id))),
                    });
                }
                UIGestureRecognizerState::Changed => {}
                // What has waited for it comes after the row that it was for.
                _ => {
                    ENDED.set(Some(Instant::now()));
                    turn::pause(AFTER + 10, TOUCH.get(), over);
                }
            }
        }
    }

    unsafe impl NSObjectProtocol for Finger {}

    unsafe impl UIGestureRecognizerDelegate for Finger {
        #[unsafe(method(gestureRecognizer:shouldRecognizeSimultaneouslyWithGestureRecognizer:))]
        fn lets_others(&self, _: &UIGestureRecognizer, _: &UIGestureRecognizer) -> bool {
            true
        }
    }
);

impl Finger {
    fn before(&self) {
        self.look();
        self.ivars().changed.set(Some(Instant::now()));
    }

    /// Tells where the rows are now, and since when.
    fn look(&self) {
        let places = (self.ivars().places)();
        let mut aim = self.ivars().aim.borrow_mut();
        match self.ivars().changed.take() {
            Some(since) => aim.laid_out(places, since),
            None => aim.went(places),
        }
    }
}

/// There is no binding for it.
fn state(touch: &UIGestureRecognizer) -> UIGestureRecognizerState {
    // SAFETY: a property that every recognizer has, of this type.
    unsafe { msg_send![touch, state] }
}

/// The table or the page holds the recognizer, and that holds its target and its delegate weakly.
pub struct Touches {
    finger: Retained<Finger>,
    touch: Retained<UILongPressGestureRecognizer>,
}

impl Touches {
    /// Sees every finger on the table, and changes nothing for anything else there. It holds the
    /// screen weakly, because that holds this.
    pub fn on(screen: &impl Aimed, table: &UIView, mtm: MainThreadMarker) -> Self {
        let (own, other) = (Weak::new(screen), Weak::new(screen));
        let finger = Finger::alloc(mtm).set_ivars(FingerIvars {
            aim: RefCell::default(),
            changed: Cell::new(None),
            places: Box::new(move || own.load().map_or_else(Vec::new, |own| own.stands())),
            instead: Box::new(move |id| {
                let own = other.load();
                own.map_or_else(Instead::default, |own| own.instead(id))
            }),
        });
        // SAFETY: NSObject's plain initializer.
        let finger: Retained<Finger> = unsafe { msg_send![super(finger), init] };
        // SAFETY: the target has the method, and `Self` keeps it.
        let touch = unsafe {
            UILongPressGestureRecognizer::initWithTarget_action(
                mtm.alloc(),
                Some(&finger),
                Some(sel!(touched:)),
            )
        };
        touch.setMinimumPressDuration(0.);
        touch.setCancelsTouchesInView(false);
        touch.setDelaysTouchesEnded(false);
        touch.setDelegate(Some(ProtocolObject::from_ref(&*finger)));
        table.addGestureRecognizer(&touch);
        ALL.with_borrow_mut(|all| all.push(Weak::from_retained(&finger)));
        Self { finger, touch }
    }

    /// Call it before anything changes that can move the rows, also if it is above the table.
    pub fn before(&self) {
        self.finger.before();
    }

    /// Somebody has moved them, or wanted others in their place, and has seen where they are.
    pub fn moved(&self) {
        self.finger.ivars().changed.set(None);
        self.finger.ivars().aim.borrow_mut().scrolls();
    }

    /// Whether the rows have to stay as they are for a finger. [`app::draw`] comes once they
    /// don't. UIKit is asked, because a table that goes away under a finger doesn't hear of its
    /// end.
    pub fn holds(&self) -> bool {
        let is_down = matches!(
            state(&self.touch),
            UIGestureRecognizerState::Began | UIGestureRecognizerState::Changed
        );
        let after = Duration::from_millis(AFTER);
        let holds = is_down || ENDED.get().is_some_and(|ended| ended.elapsed() < after);
        if holds {
            WAITS.set(true);
        }
        holds
    }
}
