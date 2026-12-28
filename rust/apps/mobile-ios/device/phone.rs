//! The phone as a check sees it: apps, what is on their screens, and how it is held. All of it
//! goes through XCUIAutomation, which sees the names that VoiceOver says.

use block2::DynBlock;
use objc2::{
    Encode, Encoding, class, msg_send,
    rc::{Allocated, Retained},
    runtime::AnyObject,
};
use objc2_foundation::{NSArray, NSError, NSInteger, NSString};

/// How long something may take to appear, in seconds.
const PATIENCE: f64 = 20.;

pub struct App(Retained<AnyObject>);

pub struct Element {
    object: Retained<AnyObject>,
    name: String,
}

#[derive(Clone, Copy)]
pub enum Kind {
    Text,
    Field,
    /// For a password.
    Secret,
    Button,
    /// Of the keyboard on the screen.
    Key,
}

/// Values of `UIDeviceOrientation`.
#[derive(Clone, Copy)]
pub enum Held {
    Upright = 1,
    Sideways = 3,
}

/// Opens an address as another app does, and says yes when iOS asks whether this one may open.
pub fn follow(link: &str) {
    // SAFETY: the one device, its system, and a URL.
    unsafe {
        let address: Retained<AnyObject> =
            msg_send![class!(NSURL), URLWithString: &*NSString::from_str(link)];
        let device: Retained<AnyObject> = msg_send![class!(XCUIDevice), sharedDevice];
        let system: Retained<AnyObject> = msg_send![&*device, system];
        let () = msg_send![&*system, openURL: &*address];
    }
    // The question is the home screen's own. iOS doesn't always ask.
    let question = App::known("com.apple.springboard").element(Kind::Button, "Open");
    if question.comes(5.) {
        question.tap();
    }
}

impl App {
    /// One that may run already. It stays as it is.
    pub fn known(id: &str) -> Self {
        // SAFETY: XCUIApplication's initializer, with what it expects.
        unsafe {
            let new: Allocated<AnyObject> = msg_send![class!(XCUIApplication), alloc];
            Self(msg_send![new, initWithBundleIdentifier: &*NSString::from_str(id)])
        }
    }

    pub fn end(&self) {
        // SAFETY: takes nothing, and waits until the app has gone.
        let () = unsafe { msg_send![&*self.0, terminate] };
    }

    /// Starts the app anew, also if it runs already.
    pub fn open(id: &str) -> Self {
        let app = Self::known(id);
        // SAFETY: takes nothing.
        let () = unsafe { msg_send![&*app.0, launch] };
        app
    }

    pub fn element(&self, kind: Kind, name: &str) -> Element {
        let app = &*self.0;
        // SAFETY: queries that every app has, and one of them by a name.
        let object = unsafe {
            let all: Retained<AnyObject> = match kind {
                Kind::Text => msg_send![app, staticTexts],
                Kind::Field => msg_send![app, textFields],
                Kind::Secret => msg_send![app, secureTextFields],
                Kind::Button => msg_send![app, buttons],
                Kind::Key => msg_send![app, keys],
            };
            msg_send![&*all, objectForKeyedSubscript: &*NSString::from_str(name)]
        };
        Element {
            object,
            name: name.into(),
        }
    }

    /// The first thing whose name has these words, such as the row of a message.
    pub fn with_words(&self, words: &str) -> Element {
        /// XCUIElementTypeAny.
        const ANY: usize = 0;
        // SAFETY: a format with one place for an object, queries that every app has, and the first
        // of what they find.
        let object = unsafe {
            let words = NSArray::from_retained_slice(&[NSString::from_str(words)]);
            let wanted: Retained<AnyObject> = msg_send![
                class!(NSPredicate),
                predicateWithFormat: &*NSString::from_str("label CONTAINS %@"),
                argumentArray: &*words
            ];
            let all: Retained<AnyObject> = msg_send![&*self.0, descendantsMatchingType: ANY];
            let found: Retained<AnyObject> = msg_send![&*all, matchingPredicate: &*wanted];
            msg_send![&*found, firstMatch]
        };
        Element {
            object,
            name: words.into(),
        }
    }

    /// The button at the beginning of the bar, whose name is that of the screen below.
    pub fn go_back(&self) {
        // SAFETY: queries that every app has, and the first of what they find.
        let object = unsafe {
            let bars: Retained<AnyObject> = msg_send![&*self.0, navigationBars];
            let buttons: Retained<AnyObject> = msg_send![&*bars, buttons];
            msg_send![&*buttons, elementBoundByIndex: 0_usize]
        };
        let back = Element {
            object,
            name: "the way back".into(),
        };
        back.tap();
    }

    /// A finger on the screen, as parts of its width and height.
    pub fn touch(&self, across: f64, down: f64) {
        // SAFETY: takes a CGVector, and what comes back can be tapped.
        unsafe {
            let at = Offset { across, down };
            let point: Retained<AnyObject> =
                msg_send![&*self.0, coordinateWithNormalizedOffset: at];
            let () = msg_send![&*point, tap];
        }
    }

    pub fn shows(&self, text: &str) {
        self.element(Kind::Text, text).wait();
    }

    /// Types where the focus is. Fails if it is nowhere.
    pub fn types(&self, text: &str) {
        // SAFETY: takes a string.
        let () = unsafe { msg_send![&*self.0, typeText: &*NSString::from_str(text)] };
    }

    /// Apple's own look at names, sizes, contrast and cut-off text. It records what it finds
    /// as failures of the running check.
    pub fn audit(&self) {
        const EVERYTHING: u64 = u64::MAX;
        // SAFETY: takes the kinds of problems, no block, and a place for an error.
        let ran: Result<(), Retained<NSError>> = unsafe {
            msg_send![
                &*self.0,
                performAccessibilityAuditWithAuditTypes: EVERYTHING,
                issueHandler: None::<&DynBlock<dyn Fn(*mut AnyObject)>>,
                error: _
            ]
        };
        if let Err(why) = ran {
            panic!("the audit didn't pass: {}", why.localizedDescription());
        }
    }
}

/// A CGVector.
#[repr(C)]
#[derive(Clone, Copy)]
struct Offset {
    across: f64,
    down: f64,
}

// SAFETY: the same two numbers, by the name that the runtime has for them.
unsafe impl Encode for Offset {
    const ENCODING: Encoding = Encoding::Struct("CGVector", &[f64::ENCODING, f64::ENCODING]);
}

impl Element {
    /// Whether it is there within so many seconds.
    pub fn comes(&self, seconds: f64) -> bool {
        // SAFETY: takes seconds.
        unsafe { msg_send![&*self.object, waitForExistenceWithTimeout: seconds] }
    }

    pub fn wait(&self) {
        assert!(self.comes(PATIENCE), "the app doesn't show “{}”", self.name);
    }

    pub fn tap(&self) {
        self.wait();
        // SAFETY: takes nothing.
        let () = unsafe { msg_send![&*self.object, tap] };
    }

    /// What a field holds.
    pub fn text(&self) -> String {
        self.wait();
        // SAFETY: takes nothing, and returns any object or none.
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![&*self.object, value] };
        let text = value.and_then(|value| value.downcast::<NSString>().ok());
        text.map_or_else(String::new, |text| text.to_string())
    }
}

pub fn hold(held: Held) {
    // SAFETY: the one device, and a value of its orientation.
    unsafe {
        let device: Retained<AnyObject> = msg_send![class!(XCUIDevice), sharedDevice];
        let () = msg_send![&*device, setOrientation: held as NSInteger];
    }
}
