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
use objc2_core_foundation::CGVector;
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSInteger, NSRect, NSString, NSUInteger, ns_string,
};

/// How long something may take to appear, in seconds.
pub const PATIENCE: f64 = 20.;
/// Between two looks at something that moves.
pub const PAUSE: Duration = Duration::from_millis(250);

thread_local! {
    /// The app that was started last.
    static STARTED: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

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
    /// A field above a list, which then shows what is found.
    Search,
    Image,
    /// All of its rows, also those that nobody sees now.
    List,
}

/// Values of `UIDeviceOrientation`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Upright = 1,
    Sideways = 3,
}

/// Some time after a sign-in, iOS asks by itself whether to save the password. It lies over the app
/// with that, and is a sheet in the app's own tree.
fn password_question() -> Option<Element> {
    const QUESTION: &str = "Save Password?";
    let app = STARTED.with_borrow(Clone::clone)?;
    // SAFETY: a query that every app has, and one of what it finds, by its name.
    let object = unsafe {
        let sheets: Retained<AnyObject> = msg_send![&*app, sheets];
        msg_send![&*sheets, objectForKeyedSubscript: &*NSString::from_str(QUESTION)]
    };
    Some(Element {
        object,
        name: QUESTION.into(),
    })
}

/// Says no to that question, and to nothing else: whatever else covers something still fails the
/// check.
///
/// Whether it has asked. iOS sometimes takes no notice of the first answer.
fn save_no_password() -> bool {
    let Some(sheet) = password_question().filter(Element::is_there) else {
        return false;
    };
    eprintln!("checks: iOS asks whether to save the password, and hears “Not Now”");
    // SAFETY: the same for the buttons in that sheet, and a gesture on one of them.
    let say_no = || unsafe {
        let buttons: Retained<AnyObject> = msg_send![&*sheet.object, buttons];
        let no: Retained<AnyObject> =
            msg_send![&*buttons, objectForKeyedSubscript: ns_string!("Not Now")];
        let () = msg_send![&*no, tap];
    };
    say_no();
    let mut said = Instant::now();
    until("iOS has stopped asking for the password", || {
        let is_gone = !sheet.is_there();
        // By then it isn't on its way out any more, so the button is still there too.
        if !is_gone && said.elapsed().as_secs() >= 5 {
            say_no();
            said = Instant::now();
        }
        is_gone
    });
    true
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

    /// Starts the app anew, also if it runs already.
    pub fn open(id: &str) -> Self {
        Self::open_with(id, &NSDictionary::new())
    }

    /// The same, but nothing comes from the disk or the server before this file is gone.
    pub fn open_held(id: &str, file: &str) -> Self {
        Self::open_naming(id, ns_string!("AULORA_HOLD"), file)
    }

    /// The same, and the app writes into this file how its player is.
    pub fn open_telling(id: &str, file: &str) -> Self {
        Self::open_naming(id, ns_string!("AULORA_PLAYS"), file)
    }

    fn open_naming(id: &str, name: &NSString, file: &str) -> Self {
        let file = NSString::from_str(file);
        Self::open_with(id, &NSDictionary::from_slices(&[name], &[&*file]))
    }

    /// The probe with the screen of a call, and with letters of this size if it isn't the usual one.
    pub fn open_call(id: &str, what: &str, letters: Option<&str>) -> Self {
        let app = Self::known(id);
        let arguments = letters.map(|letters| ["-UIPreferredContentSizeCategoryName", letters]);
        let arguments = arguments.into_iter().flatten().map(NSString::from_str);
        let arguments: Vec<_> = arguments.collect();
        let names = [ns_string!("AULORA_TRIAL")];
        let environment = NSDictionary::from_slices(&names, &[&*NSString::from_str(what)]);
        // SAFETY: two properties and a method, with what they expect.
        unsafe {
            let arguments = NSArray::from_retained_slice(&arguments);
            let () = msg_send![&*app.0, setLaunchArguments: &*arguments];
            let () = msg_send![&*app.0, setLaunchEnvironment: &*environment];
            let () = msg_send![&*app.0, launch];
        }
        app
    }

    fn open_with(id: &str, environment: &NSDictionary<NSString, NSString>) -> Self {
        let app = Self::known(id);
        // SAFETY: a property and a method, with what they expect.
        unsafe {
            let () = msg_send![&*app.0, setLaunchEnvironment: environment];
            let () = msg_send![&*app.0, launch];
        }
        STARTED.set(Some(app.0.clone()));
        app
    }

    pub fn end(&self) {
        // SAFETY: takes nothing, and waits until the app has gone.
        let () = unsafe { msg_send![&*self.0, terminate] };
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
                Kind::Search => msg_send![app, searchFields],
                Kind::Image => msg_send![app, images],
                Kind::List => msg_send![app, tables],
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

    /// In `name`, a `*` stands for anything.
    pub fn like(&self, kind: Kind, name: &str) -> Element {
        self.first(kind, "label LIKE %@", name)
    }

    /// A photo in the sheet that iOS has for picking one, but none of those that come with a
    /// simulator. These are from 2009 to 2018, and iOS says so.
    pub fn own_photo(&self) -> Element {
        const FORMAT: &str = "label BEGINSWITH %@ AND NOT label MATCHES '.*20[01][0-9].*'";
        self.first(Kind::Image, FORMAT, "Photo")
    }

    /// The one in front, if what lies behind a sheet has the same name.
    pub fn last(&self, kind: Kind, name: &str) -> Element {
        let found = self.matching(kind, "label == %@", name);
        // SAFETY: a query counts what it finds, and gives one of them by its place.
        let object = unsafe {
            let count: NSUInteger = msg_send![&*found, count];
            msg_send![&*found, elementBoundByIndex: count.saturating_sub(1)]
        };
        Element {
            object,
            name: name.into(),
        }
    }

    fn first(&self, kind: Kind, format: &str, name: &str) -> Element {
        Self::first_of(&self.all(kind), format, name)
    }

    fn first_of(all: &AnyObject, format: &str, name: &str) -> Element {
        let found = Self::matching_in(all, format, name);
        // SAFETY: a property that every query has.
        let object = unsafe { msg_send![&*found, firstMatch] };
        Element {
            object,
            name: name.into(),
        }
    }

    fn matching(&self, kind: Kind, format: &str, name: &str) -> Retained<AnyObject> {
        Self::matching_in(&self.all(kind), format, name)
    }

    fn matching_in(all: &AnyObject, format: &str, name: &str) -> Retained<AnyObject> {
        let format = NSString::from_str(format);
        let names = NSArray::from_retained_slice(&[NSString::from_str(name)]);
        // SAFETY: a predicate with the one value that its format wants, and a query for it.
        unsafe {
            let wanted: Retained<AnyObject> = msg_send![
                class!(NSPredicate),
                predicateWithFormat: &*format,
                argumentArray: &*names
            ];
            msg_send![all, matchingPredicate: &*wanted]
        }
    }

    /// Things of any kind.
    fn everything(&self) -> Retained<AnyObject> {
        /// `XCUIElementTypeAny`.
        const ANY: NSUInteger = 0;
        // SAFETY: a query that every app has.
        unsafe { msg_send![&*self.0, descendantsMatchingType: ANY] }
    }

    /// The first thing of any kind whose name has these words, such as the row of a message.
    pub fn with_words(&self, words: &str) -> Element {
        Self::first_of(&self.everything(), "label CONTAINS %@", words)
    }

    /// Taps what is in view already, once a finger reaches it. A plain [`Element::tap`] ends the
    /// whole runner if none ever does, and then nobody knows what was in its way. This says so.
    pub fn tap_seen(&self, element: &Element) {
        element.wait();
        let start = Instant::now();
        while !element.is_in_view() {
            save_no_password();
            assert!(
                start.elapsed().as_secs_f64() < 5.,
                "no finger reaches {}. In its middle are, from the outside to the inside: {}",
                element.described(),
                self.in_the_middle_of(element)
            );
            sleep(PAUSE);
        }
        element.tap();
    }

    /// Everything that has the middle of this one in its frame, containers before what is in them,
    /// and which of them the system finds under a finger.
    fn in_the_middle_of(&self, element: &Element) -> String {
        let NSRect { origin, size } = element.frame();
        let (x, y) = (origin.x + size.width / 2., origin.y + size.height / 2.);
        // SAFETY: a property that every query has.
        let all: Retained<NSArray<AnyObject>> =
            unsafe { msg_send![&*self.everything(), allElementsBoundByIndex] };
        let mut found = vec![];
        for object in all {
            let name = String::new();
            let one = Element { object, name };
            // The other properties fail the check without one.
            if !one.is_there() {
                continue;
            }
            let NSRect { origin, size } = one.frame();
            let is_across = (origin.x..origin.x + size.width).contains(&x);
            if is_across && (origin.y..origin.y + size.height).contains(&y) {
                let reach = if one.is_in_view() {
                    "found"
                } else {
                    "not found"
                };
                found.push(format!("{} ({reach})", one.described()));
            }
        }
        found.join("; ")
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

    /// A finger where this is now, without another look before it: for what hides by itself after a
    /// moment. [`Element::tap`] looks several times.
    pub fn touch_at_once(&self, what: &Element) {
        // SAFETY: a property that every element has, and so has the app.
        let all: NSRect = unsafe { msg_send![&*self.0, frame] };
        let own = what.frame();
        let across = (own.origin.x + own.size.width / 2. - all.origin.x) / all.size.width;
        let down = (own.origin.y + own.size.height / 2. - all.origin.y) / all.size.height;
        self.touch(across, down);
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

    /// The first list, once a finger reaches it. A swipe looks for nothing by itself, and one that
    /// goes to a question of iOS moves no list.
    fn list(&self) -> Element {
        let all = self.all(Kind::List);
        let list = Element {
            // SAFETY: the first of what a query finds.
            object: unsafe { msg_send![&*all, firstMatch] },
            name: "a list".into(),
        };
        list.wait_for_a_finger();
        list
    }

    /// A finger goes across the list from right to left.
    pub fn swipe_left(&self) {
        // SAFETY: a gesture that every element has.
        let () = unsafe { msg_send![&*self.list().object, swipeLeft] };
    }

    /// The same upwards, to what is further down.
    fn swipe_up(&self) {
        // SAFETY: a gesture that every element has.
        let () = unsafe { msg_send![&*self.list().object, swipeUp] };
    }

    /// A finger goes up over the middle of the screen, whatever is there.
    pub fn scroll(&self) {
        // SAFETY: a gesture that every element has.
        let () = unsafe { msg_send![&*self.0, swipeUp] };
    }

    /// Opens a row that can be below the screen, where a list has no cells yet.
    pub fn open_row(&self, name: &str) {
        let row = self.begins(Kind::Row, name);
        if !row.comes(3.) {
            self.swipe_up();
        }
        row.tap();
    }

    /// Taps "Sign in", and goes on once iOS has asked whether to save the password. It has done so
    /// after every sign-in that we have a log of, up to 7 s later in a fresh simulator. Whoever
    /// didn't wait for that could tap just when the sheet came.
    pub fn signs_in(&self) {
        const LONGEST: f64 = 15.;
        self.element(Kind::Button, "Sign in").tap();
        let has_asked = password_question().is_some_and(|sheet| sheet.comes(LONGEST));
        if !(has_asked && save_no_password()) {
            eprintln!("checks: iOS hasn't asked whether to save the password");
            return;
        }
        let list = self.list();
        until("a finger reaches what was below the question", || {
            list.is_in_view()
        });
    }

    /// Types where the focus is. Fails if it is nowhere.
    pub fn types(&self, text: &str) {
        save_no_password();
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
                if is_no_fault(issue) {
                    eprintln!("checks: the audit passes over {}", described(issue));
                    return Bool::YES;
                }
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

/// Two things, and nothing else. The button that empties a search field is too small for the audit
/// in every app. It is Apple's own, and so is its place. And the title of a file is what somebody
/// has called it, also if that is no word: `files.mjs` of the Android app has made the one here.
fn is_no_fault(issue: &AnyObject) -> bool {
    /// `XCUIAccessibilityAuditTypeHitRegion`
    const TOO_SMALL: u64 = 1 << 2;
    /// `XCUIAccessibilityAuditTypeSufficientElementDescription`
    const NO_WORD: u64 = 1 << 3;
    // SAFETY: two properties of an XCUIAccessibilityAuditIssue.
    let (kind, element): (u64, Option<Retained<AnyObject>>) =
        unsafe { (msg_send![issue, auditType], msg_send![issue, element]) };
    let name = match kind {
        TOO_SMALL => "Clear text",
        NO_WORD => "huts.csv",
        _ => return false,
    };
    let name = name.to_owned();
    let element = element.map(|object| Element { object, name });
    element.is_some_and(|own| own.is_there() && own.label() == own.name)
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

/// Keeps a picture of the screen for whoever wants to look at it, also if nothing is wrong.
pub fn photograph(path: &str) {
    eprintln!("checks: the screen is {}", photographed(path));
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

    /// Of one that is there.
    fn label(&self) -> String {
        // SAFETY: a property that every element has.
        let label: Retained<NSString> = unsafe { msg_send![&*self.object, label] };
        label.to_string()
    }

    /// Whether somebody sees all of it in this list, or at least a part of it.
    pub fn is_seen_in(&self, list: &Self, whole: bool) -> bool {
        if !self.is_there() {
            return false;
        }
        let ends = |rect: NSRect| (rect.origin.y, rect.origin.y + rect.size.height);
        let ((top, bottom), (first, last)) = (ends(self.frame()), ends(list.frame()));
        if whole {
            // What the two say can differ by less than a point.
            top > first - 1. && bottom < last + 1.
        } else {
            top < last && bottom > first
        }
    }

    /// Its type, as a number of `XCUIElementType`, its name and its place.
    fn described(&self) -> String {
        // The other properties fail the check without one.
        if !self.is_there() {
            return "an element that isn't there any more".into();
        }
        // SAFETY: a property that every element has.
        let kind: NSUInteger = unsafe { msg_send![&*self.object, elementType] };
        let label = self.label();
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

    /// The same, and looks more often. [`Self::comes`] looks once a second, and by then something
    /// that hides by itself can be gone again.
    pub fn comes_briefly(&self, seconds: f64) -> bool {
        let start = Instant::now();
        while !self.is_there() {
            if start.elapsed().as_secs_f64() >= seconds {
                return false;
            }
            sleep(PAUSE);
        }
        true
    }

    pub fn wait(&self) {
        assert!(self.comes(PATIENCE), "the app doesn't show “{}”", self.name);
    }

    /// Until it is there, and without that question of iOS on it.
    ///
    /// The question is out of the tree up to 0.2 s before its sheet begins to go. For the 0.5 s
    /// that this takes, `UIKit` ignores every finger in the app. The runner waits for a movement
    /// before each gesture, but only for one that has begun. So this waits until the sheet lets a
    /// finger through, which it does once it goes, and leaves the rest to the runner.
    fn wait_for_a_finger(&self) {
        const LONGEST: f64 = 5.;
        self.wait();
        if self.is_in_view() || !save_no_password() {
            return;
        }
        // What is below the end of the screen doesn't come into view by waiting. The runner looks
        // for that by itself, and says so if it can't reach it.
        let start = Instant::now();
        while !self.is_in_view() && start.elapsed().as_secs_f64() < LONGEST {
            sleep(PAUSE);
        }
    }

    pub fn tap(&self) {
        self.wait_for_a_finger();
        // SAFETY: takes nothing.
        let () = unsafe { msg_send![&*self.object, tap] };
    }

    /// A tap at this place in it, in parts of its size from its corner.
    fn tap_at(&self, place: CGVector) {
        self.wait_for_a_finger();
        // SAFETY: a place in the element, and a gesture there.
        unsafe {
            let place: Retained<AnyObject> =
                msg_send![&*self.object, coordinateWithNormalizedOffset: place];
            let () = msg_send![&*place, tap];
        }
    }

    /// Where it is on the screen, for what XCTest takes for covered although a finger reaches it.
    /// That is so with the photos in Apple's own sheet.
    pub fn touch(&self) {
        self.tap_at(CGVector { dx: 0.5, dy: 0.5 });
    }

    /// As a thumb does into the empty space behind a short text. [`Self::tap`] isn't that: the
    /// runner taps a field where its text begins, and the caret then belongs there.
    pub fn tap_behind(&self) {
        self.tap_at(CGVector { dx: 0.9, dy: 0.5 });
    }

    /// Until a menu opens.
    pub fn hold(&self) {
        self.wait_for_a_finger();
        // SAFETY: takes seconds.
        let () = unsafe { msg_send![&*self.object, pressForDuration: 1.5_f64] };
    }

    /// A finger lifts it, goes across to the right edge, stays there for so many seconds, and lets
    /// go.
    ///
    /// A card is lifted after less than half a second, and goes along from then on.
    pub fn carry_right(&self, stays: f64) {
        self.wait_for_a_finger();
        let place = |dx| CGVector { dx, dy: 0.5 };
        // SAFETY: two places in the element, and a gesture between them. It takes a speed in points
        // for each second, and seconds.
        unsafe {
            let from: Retained<AnyObject> =
                msg_send![&*self.object, coordinateWithNormalizedOffset: place(0.4)];
            let to: Retained<AnyObject> =
                msg_send![&*self.object, coordinateWithNormalizedOffset: place(0.98)];
            let () = msg_send![
                &*from,
                pressForDuration: 1.0_f64,
                thenDragToCoordinate: &*to,
                withVelocity: 100.0_f64,
                thenHoldForDuration: stays
            ];
        }
    }

    /// Without waiting for it.
    pub fn is_there(&self) -> bool {
        // SAFETY: a property that every element has.
        unsafe { msg_send![&*self.object, exists] }
    }

    /// Whether it is the one of several that somebody has chosen.
    pub fn is_selected(&self) -> bool {
        // SAFETY: the getter of a property that every element has.
        self.is_there() && unsafe { msg_send![&*self.object, isSelected] }
    }

    /// Whether a tap does something.
    pub fn is_enabled(&self) -> bool {
        // SAFETY: the getter of a property that every element has.
        self.is_there() && unsafe { msg_send![&*self.object, isEnabled] }
    }

    /// Whether a finger could reach it now: it is in view, and nothing lies on it.
    pub fn is_in_view(&self) -> bool {
        // SAFETY: a property that every element has.
        unsafe { msg_send![&*self.object, isHittable] }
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

/// Looks until it `is_so`, as long as something may take to appear.
pub fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(
            start.elapsed().as_secs_f64() < PATIENCE,
            "it takes too long until {what}"
        );
        sleep(PAUSE);
    }
}

pub fn hold(held: Held) {
    // SAFETY: the one device, and a value of its orientation.
    unsafe {
        let device: Retained<AnyObject> = msg_send![class!(XCUIDevice), sharedDevice];
        let () = msg_send![&*device, setOrientation: held as NSInteger];
    }
}
