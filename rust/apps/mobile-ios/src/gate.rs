//! Keeps a finger from what has just come by itself: the card of a call that rings, the place where
//! it lay, a whole screen in place of another, or other buttons on the page of a call.
//! `aulora_screens::aim` says for how long.
//!
//! The window decides that when the finger comes down. One that came too early belongs to the window
//! until it is gone, so it reaches nothing, neither what has come nor what lies below that.
use std::cell::{Cell, RefCell};
use std::time::Instant;

use aulora_api::Id;
use aulora_screens::aim::{Came, Over};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::{NSPoint, NSRect};
use objc2_ui_kit::{
    UIAccessibilityIsSwitchControlRunning, UIAccessibilityIsVoiceOverRunning, UIEvent, UIEventType,
    UIView, UIWindow, UIWindowScene,
};

thread_local! {
    /// The call that rings, by its account and its ID.
    static CARD: RefCell<Over<(u64, Id)>> = RefCell::default();
    /// Where its card lies, or lay last.
    static PLACE: Cell<Option<NSRect>> = const { Cell::new(None) };
    /// The screen that is in front has come by itself.
    static SCREEN: Cell<Option<Came>> = const { Cell::new(None) };
    static BY_HAND: Cell<bool> = const { Cell::new(false) };
    /// A cover lies over everything.
    static HIDES: Cell<bool> = const { Cell::new(false) };
}

/// Whatever `run` changes is what somebody has just asked for with a tap, so nobody has to wait
/// for it.
pub fn by_hand(run: impl FnOnce()) {
    let before = BY_HAND.replace(true);
    run();
    BY_HAND.set(before);
}

/// There is another screen in front now, or other buttons on it.
pub fn changed() {
    if !BY_HAND.get() {
        SCREEN.set(Some(Came::at(Instant::now())));
    }
}

/// This call rings now, or none does. The same one may be said as often as somebody likes.
pub fn rings(call: Option<(u64, Id)>) {
    CARD.with_borrow_mut(|card| card.shows(call, Instant::now()));
}

/// Its card lies there now. That stays the place once it is gone.
pub fn lies(place: NSRect) {
    PLACE.set(Some(place));
}

/// How far down the window the card reaches while it lies there. Nothing above that can be read.
pub fn covered() -> f64 {
    let is_there = CARD.with_borrow(Over::is_there);
    let place = PLACE.get().filter(|_| is_there);
    place.map_or(0., |place| place.origin.y + place.size.height)
}

/// The app hides itself behind a cover now, or doesn't any more.
pub fn hides(on: bool) {
    HIDES.set(on);
}

/// Whether nothing at all can be read.
pub fn is_hidden() -> bool {
    HIDES.get()
}

/// Somebody presses a button on the card. Say it before that does anything.
pub fn answers() {
    CARD.with_borrow_mut(Over::used);
}

/// Whether a finger that comes down here now is for something that was there before.
fn is_early(point: NSPoint) -> bool {
    // What somebody chooses with one of these has been read out or shown to them.
    if UIAccessibilityIsVoiceOverRunning() || UIAccessibilityIsSwitchControlRunning() {
        return false;
    }
    let now = Some(Instant::now());
    let is_on_card = PLACE.get().is_some_and(|NSRect { origin, size }| {
        (origin.x..origin.x + size.width).contains(&point.x)
            && (origin.y..origin.y + size.height).contains(&point.y)
    });
    let is_new = SCREEN.get().is_some_and(|screen| !screen.counts(now));
    is_new || (is_on_card && !CARD.with_borrow(|card| card.counts(now)))
}

define_class!(
    // SAFETY: UIWindow can be subclassed. The override returns a view of this window, as UIKit
    // expects. No Drop.
    #[unsafe(super(UIWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraWindow"]
    pub struct Guarded;

    impl Guarded {
        /// UIKit asks this once for each finger that comes down. Others ask too, such as a check
        /// that looks for something, and they bring no event. A card that a finger carries brings
        /// an event of its own, and its finger came down long before.
        #[unsafe(method_id(hitTest:withEvent:))]
        fn hit(&self, point: NSPoint, event: Option<&UIEvent>) -> Option<Retained<UIView>> {
            let is_touch = event.is_some_and(|event| event.r#type() == UIEventType::Touches);
            if is_touch && is_early(point) {
                Some(Retained::into_super(Retained::into_super(self.retain())))
            } else {
                // SAFETY: matches UIView's declaration, with the arguments that came.
                unsafe { msg_send![super(self), hitTest: point, withEvent: event] }
            }
        }
    }

    unsafe impl NSObjectProtocol for Guarded {}
);

impl Guarded {
    pub fn new(scene: &UIWindowScene, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: UIWindow's initializer for a scene.
        unsafe { msg_send![super(this), initWithWindowScene: scene] }
    }
}
