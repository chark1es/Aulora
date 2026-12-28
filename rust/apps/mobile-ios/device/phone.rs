//! The phone as a check sees it: apps, what is on their screens, and how it is held. All of it
//! goes through XCUIAutomation, which sees the names that VoiceOver says.

use block2::DynBlock;
use objc2::{
    class, msg_send,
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
    /// With several lines.
    Area,
    /// Whose text nobody sees.
    Secret,
    Button,
    /// Of a list.
    Row,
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

    fn all(&self, kind: Kind) -> Retained<AnyObject> {
        let app = &*self.0;
        // SAFETY: queries that every app has.
        unsafe {
            match kind {
                Kind::Text => msg_send![app, staticTexts],
                Kind::Field => msg_send![app, textFields],
                Kind::Area => msg_send![app, textViews],
                Kind::Secret => msg_send![app, secureTextFields],
                Kind::Button => msg_send![app, buttons],
                Kind::Row => msg_send![app, cells],
                Kind::Key => msg_send![app, keys],
            }
        }
    }

    /// The first whose name begins like this, for one that says more, such as how much is new
    /// in it.
    pub fn begins(&self, kind: Kind, name: &str) -> Element {
        self.first(kind, "label BEGINSWITH %@", name)
    }

    pub fn contains(&self, kind: Kind, name: &str) -> Element {
        self.first(kind, "label CONTAINS %@", name)
    }

    pub fn ends(&self, kind: Kind, name: &str) -> Element {
        self.first(kind, "label ENDSWITH %@", name)
    }

    fn first(&self, kind: Kind, format: &str, name: &str) -> Element {
        let all = self.all(kind);
        let format = NSString::from_str(format);
        let names = NSArray::from_retained_slice(&[NSString::from_str(name)]);
        // SAFETY: a predicate with the one value that its format wants, and a query for it.
        let object = unsafe {
            let wanted: Retained<AnyObject> = msg_send![
                class!(NSPredicate),
                predicateWithFormat: &*format,
                argumentArray: &*names
            ];
            let found: Retained<AnyObject> = msg_send![&*all, matchingPredicate: &*wanted];
            msg_send![&*found, firstMatch]
        };
        Element {
            object,
            name: name.into(),
        }
    }

    pub fn element(&self, kind: Kind, name: &str) -> Element {
        let all = self.all(kind);
        // SAFETY: a query can be asked for one by its name.
        let object =
            unsafe { msg_send![&*all, objectForKeyedSubscript: &*NSString::from_str(name)] };
        Element {
            object,
            name: name.into(),
        }
    }

    pub fn shows(&self, text: &str) {
        self.element(Kind::Text, text).wait();
    }

    /// To the screen before. The button has the name of that one, or none.
    pub fn back(&self) {
        // SAFETY: the first button in the bar above the screen, and a gesture on it.
        unsafe {
            let bars: Retained<AnyObject> = msg_send![&*self.0, navigationBars];
            let buttons: Retained<AnyObject> = msg_send![&*bars, buttons];
            let first: Retained<AnyObject> = msg_send![&*buttons, firstMatch];
            let () = msg_send![&*first, tap];
        }
    }

    /// A finger goes across the list from right to left.
    pub fn swipe_left(&self) {
        // SAFETY: the first table of the app, and a gesture on it.
        unsafe {
            let tables: Retained<AnyObject> = msg_send![&*self.0, tables];
            let first: Retained<AnyObject> = msg_send![&*tables, firstMatch];
            let () = msg_send![&*first, swipeLeft];
        }
    }

    /// Types where the focus is. Fails if it is nowhere.
    pub fn types(&self, text: &str) {
        // SAFETY: takes a string.
        let () = unsafe { msg_send![&*self.0, typeText: &*NSString::from_str(text)] };
    }

    /// Apple's own look at names, sizes, contrast and cut-off text. It records what it finds
    /// as failures of the running check, which no second try takes back. Only an audit that
    /// ran out of time says nothing about the app, and gets one more.
    pub fn audit(&self) {
        const TOO_SLOW: &str = "Audit failed to complete in time";
        let mut ran = self.audit_once();
        if ran.as_ref().is_err_and(|why| why == TOO_SLOW) {
            eprintln!("checks: the audit ran out of time, and gets one more try");
            ran = self.audit_once();
        }
        if let Err(why) = ran {
            panic!("the audit didn't pass: {why}");
        }
    }

    fn audit_once(&self) -> Result<(), String> {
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
        ran.map_err(|why| why.localizedDescription().to_string())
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

    /// Until a menu opens.
    pub fn hold(&self) {
        self.wait();
        // SAFETY: takes seconds.
        let () = unsafe { msg_send![&*self.object, pressForDuration: 1.5_f64] };
    }

    /// Without waiting for it.
    pub fn is_there(&self) -> bool {
        // SAFETY: a property that every element has.
        unsafe { msg_send![&*self.object, exists] }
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
