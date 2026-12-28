//! The phone as a check sees it: apps, what is on their screens, and how it is held. All of it
//! goes through XCUIAutomation, which sees the names that VoiceOver says.

use block2::DynBlock;
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::AnyObject,
};
use objc2_foundation::{NSError, NSInteger, NSString};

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

impl App {
    /// Starts the app anew, also if it runs already.
    pub fn open(id: &str) -> Self {
        // SAFETY: XCUIApplication's initializer and a method, with what they expect.
        unsafe {
            let new: Allocated<AnyObject> = msg_send![class!(XCUIApplication), alloc];
            let app: Retained<AnyObject> =
                msg_send![new, initWithBundleIdentifier: &*NSString::from_str(id)];
            let () = msg_send![&*app, launch];
            Self(app)
        }
    }

    pub fn element(&self, kind: Kind, name: &str) -> Element {
        let app = &*self.0;
        // SAFETY: queries that every app has, and one of them by a name.
        let object = unsafe {
            let all: Retained<AnyObject> = match kind {
                Kind::Text => msg_send![app, staticTexts],
                Kind::Field => msg_send![app, textFields],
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

impl Element {
    pub fn wait(&self) {
        // SAFETY: takes seconds.
        let found: bool =
            unsafe { msg_send![&*self.object, waitForExistenceWithTimeout: PATIENCE] };
        assert!(found, "the app doesn't show “{}”", self.name);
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
