//! A made-up call for `device/probe.rs`. The simulator has no LiveKit, so no app can be in a call
//! there, and its screen still has to be looked at. Only with the feature `trial`, which nothing
//! that people get has.
use std::cell::RefCell;

use aulora_api::Id;
use aulora_screens::calling::{Call, Person, Transcript};
use aulora_screens::view::{Shape, View};
use objc2::MainThreadMarker;
use objc2::rc::{Retained, Weak};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;
use objc2_ui_kit::UIViewController;

use crate::call::CallScreen;
use crate::gate;
use crate::screen::Place;

thread_local! {
    static CALL: RefCell<Option<Call>> = const { RefCell::new(None) };
    static SCREEN: RefCell<Option<Weak<CallScreen>>> = const { RefCell::new(None) };
}

pub(crate) fn call() -> Option<Call> {
    CALL.with_borrow(Clone::clone)
}

/// The title says it, so that the checks can read it.
pub(crate) fn notice_shown(shown: bool) {
    let screen = SCREEN.with_borrow(|screen| screen.as_ref()?.load());
    if let Some(screen) = screen {
        let words = if shown {
            "It can be read"
        } else {
            "It can’t be read"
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
