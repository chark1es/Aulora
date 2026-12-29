//! A made-up call for `device/probe.rs`. The simulator has no LiveKit, so no app can be in a call
//! there, and its screen still has to be looked at. Only with the feature `trial`, which nothing
//! that people get has.
use std::cell::{Cell, RefCell};

use aulora_api::Id;
use aulora_screens::calling::{Call, Person, Ringing, Transcript};
use aulora_screens::view::{Action, Button, Face, Shape, View};
use objc2::MainThreadMarker;
use objc2::rc::{Retained, Weak};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_ui_kit::UIViewController;

use crate::call::CallScreen;
use crate::front::Front;
use crate::gate;
use crate::screen::Place;

thread_local! {
    static CALL: RefCell<Option<Call>> = const { RefCell::new(None) };
    static SCREEN: RefCell<Option<Weak<CallScreen>>> = const { RefCell::new(None) };
    /// The app has to hide itself as soon as the sentences can be read.
    static HIDES: Cell<bool> = const { Cell::new(false) };
    /// Whether nothing could be seen then.
    static HIDDEN: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Say it before [`in_a_call`].
pub fn then_hides() {
    HIDES.set(true);
}

/// Covers the call for a moment, as for the app switcher, and another one rings meanwhile. Whether
/// nothing of the two could be seen.
fn hides_both(screen: &CallScreen) -> bool {
    let window = screen.view().and_then(|view| view.window());
    let (Some(window), Some(call)) = (window, Id::new("another")) else {
        return false;
    };
    let ringing = Ringing {
        account: 1,
        call,
        title: "Nina Finch".into(),
        text: "Calls you in Ridgeline".into(),
        face: Face::default(),
        makes_sound: false,
        buttons: vec![Button::main(Action::Back, "Answer")],
    };
    let front = Front::default();
    front.cover(&window);
    let is_unread = !screen.can_be_read();
    front.show_ringing(Some(&ringing), &window);
    let is_covered = front.hides_all(&window);
    front.show_ringing(None, &window);
    front.uncover();
    is_unread && is_covered
}

pub(crate) fn call() -> Option<Call> {
    CALL.with_borrow(Clone::clone)
}

/// The title says it, so that the checks can read it.
pub(crate) fn notice_shown(shown: bool) {
    let screen = SCREEN.with_borrow(|screen| screen.as_ref()?.load());
    if let Some(screen) = screen {
        if shown && HIDES.take() {
            HIDDEN.set(Some(hides_both(&screen)));
        }
        let words = match (HIDDEN.get(), shown) {
            (Some(true), _) => "Nothing can be seen",
            (Some(false), _) => "Something can be seen",
            (None, true) => "It can be read",
            (None, false) => "It can’t be read",
        };
        screen.setTitle(Some(&NSString::from_str(words)));
    }
}

/// The screen of a call with many people, which is being transcribed. If it is `covered`, another
/// one rings, and its card lies on the sentences about that.
pub fn in_a_call(covered: bool, mtm: MainThreadMarker) -> Retained<UIViewController> {
    let names = [
        "Theo Park",
        "Nina Finch",
        "Ana Reyes",
        "Mira Solen",
        "Ola Berg",
        "Jun Mori",
        "Sam Hale",
        "Ida Lund",
        "Leo Marsh",
        "Eva Stone",
    ];
    let people = names.map(|name| Person {
        seat: name.into(),
        name: name.into(),
        is_guest: false,
        is_self: false,
        is_speaking: false,
        is_muted: true,
        detail: "Muted".into(),
    });
    CALL.set(Some(Call {
        account: 1,
        turn: 1,
        title: "general".into(),
        state: None,
        since: None,
        people: people.to_vec(),
        stage: vec![],
        is_muted: true,
        is_deafened: false,
        holds: false,
        is_talking: false,
        is_reduced: false,
        camera: None,
        can_float: false,
        screen: Some(false),
        is_interrupted: false,
        wants_microphone: false,
        transcript: Some(Transcript {
            sentence: "This call is being transcribed.",
            own_voice: Some("What you say on this device isn’t written down."),
            unheard: Some("The others can’t hear you until you’ve had time to read this."),
        }),
        question: None,
        ended: None,
        goes_on: true,
        outputs: vec![],
        output: None,
    }));
    if covered {
        gate::rings(Id::new("another").map(|call| (1, call)));
        let size = CGSize::new(2_000., 300.);
        gate::lies(CGRect::new(CGPoint::new(0., 0.), size));
    }
    let view = View {
        shape: Shape {
            call: true,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: vec![],
    };
    let screen = CallScreen::new(&view, Place::Above, mtm);
    SCREEN.set(Some(Weak::from_retained(&screen)));
    Retained::into_super(screen)
}
