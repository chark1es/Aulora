//! The phone as a check sees it: apps, what is on their screens, and how it is held. All of it
//! goes through XCUIAutomation, which sees the names that VoiceOver says.

use std::{
    cell::RefCell,
    rc::Rc,
    thread::sleep,
    time::{Duration, Instant},
};

use block2::RcBlock;
use objc2::{
    Encode, Encoding, class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyObject, Bool},
};
use objc2_foundation::{NSArray, NSError, NSInteger, NSRect, NSString, NSUInteger};

/// How long something may take to appear, in seconds.
pub const PATIENCE: f64 = 20.;
/// Between two looks at something that moves.
pub const PAUSE: Duration = Duration::from_millis(250);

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
#[derive(Clone, Copy, PartialEq, Eq)]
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

    /// From a check that has failed: what is on the screen now, as a picture, and as the app
    /// describes it, beside the other evidence. Says where, or what went wrong.
    pub fn keep(id: &str, pictures: &str) -> String {
        /// `XCUIApplicationStateRunningForeground`.
        const IN_FRONT: NSUInteger = 4;
        let picture = photographed(&format!("{pictures}-failed.png"));
        // SAFETY: XCUIApplication's initializer, and a property. Neither starts the app.
        let (app, state): (Retained<AnyObject>, NSUInteger) = unsafe {
            let new: Allocated<AnyObject> = msg_send![class!(XCUIApplication), alloc];
            let app: Retained<AnyObject> =
                msg_send![new, initWithBundleIdentifier: &*NSString::from_str(id)];
            let state = msg_send![&*app, state];
            (app, state)
        };
        if state != IN_FRONT {
            return format!("{picture}. The app isn't in front, its state is {state}");
        }
        // SAFETY: a property that every object has. This one has every element in it.
        let tree: Retained<NSString> = unsafe { msg_send![&*app, debugDescription] };
        let path = format!("{pictures}-failed.txt");
        match std::fs::write(&path, tree.to_string()) {
            Ok(()) => format!("{picture}, and described in {path}"),
            Err(why) => format!("{picture}. No description could be written to {path}: {why}"),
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
        Self::first_of(&self.all(kind), format, name)
    }

    fn first_of(all: &AnyObject, format: &str, name: &str) -> Element {
        let format = NSString::from_str(format);
        let names = NSArray::from_retained_slice(&[NSString::from_str(name)]);
        // SAFETY: a predicate with the one value that its format wants, and a query for it.
        let object = unsafe {
            let wanted: Retained<AnyObject> = msg_send![
                class!(NSPredicate),
                predicateWithFormat: &*format,
                argumentArray: &*names
            ];
            let found: Retained<AnyObject> = msg_send![all, matchingPredicate: &*wanted];
            msg_send![&*found, firstMatch]
        };
        Element {
            object,
            name: name.into(),
        }
    }

    /// The first thing of any kind whose name has these words, such as the row of a message.
    pub fn with_words(&self, words: &str) -> Element {
        /// `XCUIElementTypeAny`.
        const ANY: NSUInteger = 0;
        // SAFETY: a query that every app has.
        let all: Retained<AnyObject> = unsafe { msg_send![&*self.0, descendantsMatchingType: ANY] };
        Self::first_of(&all, "label CONTAINS %@", words)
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

    /// Types where the focus is. Fails if it is nowhere.
    pub fn types(&self, text: &str) {
        // SAFETY: takes a string.
        let () = unsafe { msg_send![&*self.0, typeText: &*NSString::from_str(text)] };
    }

    /// Holds the phone like this, and waits until the turning is over: the window has its new
    /// shape, and neither it nor this title has moved between two looks.
    pub fn turn(&self, held: Held, title: &str) {
        hold(held);
        let title = self.element(Kind::Text, title);
        title.wait();
        // SAFETY: a query that every app has, and the first of what it finds.
        let window = unsafe {
            let windows: Retained<AnyObject> = msg_send![&*self.0, windows];
            let object = msg_send![&*windows, firstMatch];
            Element {
                object,
                name: "the window".into(),
            }
        };
        window.wait();
        let start = Instant::now();
        let mut before = None;
        loop {
            let now = (window.frame(), title.frame());
            let size = now.0.size;
            let has_turned = (size.width > size.height) == (held == Held::Sideways);
            if has_turned && before == Some(now) {
                return;
            }
            assert!(
                start.elapsed().as_secs_f64() < PATIENCE,
                "the screen still moves, or hasn't turned: {now:?}"
            );
            before = Some(now);
            sleep(PAUSE);
        }
    }

    /// Apple's own look at names, sizes, contrast and cut-off text. What it finds fails the
    /// check, and is described there, with a picture among the evidence. There is no second try
    /// for that. Only an audit that ran out of time says nothing about the app, and gets one.
    pub fn audit(&self, pictures: &str) {
        const TOO_SLOW: &str = "Audit failed to complete in time";
        let found = Rc::new(RefCell::new(vec![]));
        let mut ran = self.audit_once(pictures, &found);
        if ran.as_ref().is_err_and(|why| why == TOO_SLOW) {
            eprintln!("checks: the audit ran out of time, and gets one more try");
            ran = self.audit_once(pictures, &found);
        }
        // Whatever else came of it.
        let found = found.take();
        assert!(found.is_empty(), "the audit found: {}", found.join("; "));
        if let Err(why) = ran {
            panic!("the audit didn't pass: {why}");
        }
    }

    fn audit_once(&self, pictures: &str, found: &Rc<RefCell<Vec<String>>>) -> Result<(), String> {
        const EVERYTHING: u64 = u64::MAX;
        let (pictures, found) = (pictures.to_owned(), found.clone());
        let heard = RcBlock::new(move |issue: *mut AnyObject| {
            // SAFETY: an XCUIAccessibilityAuditIssue, or nil, for as long as this runs.
            if let Some(issue) = unsafe { issue.as_ref() } {
                let picture = format!("{pictures}-finding-{}.png", found.borrow().len() + 1);
                let words = format!("{}, {}", described(issue), photographed(&picture));
                eprintln!("checks: the audit found {words}");
                found.borrow_mut().push(words);
            }
            // Yes would mean that it is no problem.
            Bool::NO
        });
        // SAFETY: takes the kinds of problems, a block that says whether to pass over one, and a
        // place for an error. It calls the block before it returns.
        let ran: Result<(), Retained<NSError>> = unsafe {
            msg_send![
                &*self.0,
                performAccessibilityAuditWithAuditTypes: EVERYTHING,
                issueHandler: &*heard,
                error: _
            ]
        };
        ran.map_err(|why| why.localizedDescription().to_string())
    }
}

/// What the audit says about one of its findings, and what it is about.
fn described(issue: &AnyObject) -> String {
    // SAFETY: the properties of an XCUIAccessibilityAuditIssue.
    let (short, long, kind, element) = unsafe {
        let short: Option<Retained<NSString>> = msg_send![issue, compactDescription];
        let long: Option<Retained<NSString>> = msg_send![issue, detailedDescription];
        let kind: u64 = msg_send![issue, auditType];
        let element: Option<Retained<AnyObject>> = msg_send![issue, element];
        (short, long, kind, element)
    };
    let words = |text: Option<Retained<NSString>>| text.map_or_else(String::new, |t| t.to_string());
    let about = element.map_or_else(
        || "no element".to_owned(),
        |object| {
            let name = String::new();
            Element { object, name }.described()
        },
    );
    let (short, long) = (words(short), words(long));
    format!("“{short}” ({long}), audit type {kind:#x}, about {about}")
}

/// Puts a picture of the screen there, and says so. A file on the Mac, because the
/// simulator's programs are the Mac's own.
fn photographed(path: &str) -> String {
    // SAFETY: the one screen, a picture of it, its bytes, and a method that writes them.
    let is_there: bool = unsafe {
        let screen: Retained<AnyObject> = msg_send![class!(XCUIScreen), mainScreen];
        let picture: Retained<AnyObject> = msg_send![&*screen, screenshot];
        let bytes: Retained<AnyObject> = msg_send![&*picture, PNGRepresentation];
        msg_send![&*bytes, writeToFile: &*NSString::from_str(path), atomically: true]
    };
    if is_there {
        format!("seen in {path}")
    } else {
        format!("and no picture could be written to {path}")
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
    /// In points of the screen.
    pub fn frame(&self) -> NSRect {
        // SAFETY: a property that every element has.
        unsafe { msg_send![&*self.object, frame] }
    }

    /// Its type, as a number of `XCUIElementType`, its name and its place.
    fn described(&self) -> String {
        // The other properties fail the check without one.
        if !self.is_there() {
            return "an element that isn't there any more".into();
        }
        // SAFETY: properties that every element has.
        let (kind, label): (NSUInteger, Retained<NSString>) = unsafe {
            (
                msg_send![&*self.object, elementType],
                msg_send![&*self.object, label],
            )
        };
        let (at, size) = (self.frame().origin, self.frame().size);
        format!(
            "“{label}”, element type {kind}, {} × {} at {}, {}",
            size.width, size.height, at.x, at.y
        )
    }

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
