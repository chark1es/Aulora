//! The check itself, and how the runner finds it.

use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
};

use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use objc2_foundation::{NSInteger, NSString};

/// Runs when the runner loads this library, before it looks for tests.
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static REGISTER: extern "C" fn() = register;

/// Makes a test case without any Objective-C. Whether the runner finds one that no compiler
/// has listed is one of the things to prove.
extern "C" fn register() {
    let Some(case) = AnyClass::get(c"XCTestCase") else {
        eprintln!("checks: there is no XCTestCase");
        return;
    };
    let Some(mut builder) = ClassBuilder::new(c"AuloraChecks", case) else {
        return;
    };
    // SAFETY: a test takes nothing beside itself and returns nothing.
    unsafe {
        builder.add_method(sel!(testProbe), test_probe as extern "C-unwind" fn(_, _));
    }
    builder.register();
}

extern "C-unwind" fn test_probe(case: &AnyObject, _: Sel) {
    run(case);
}

/// The same for a test case that a compiler has listed.
///
/// # Safety
///
/// `case` is a running `XCTestCase`.
#[unsafe(no_mangle)]
pub unsafe extern "C-unwind" fn aulora_check(case: &AnyObject) {
    run(case);
}

/// A panic is a failed check, and must not go on through Objective-C.
fn run(case: &AnyObject) {
    if let Err(why) = catch_unwind(AssertUnwindSafe(probe)) {
        fail(case, &words(&*why));
    }
}

fn words(why: &(dyn Any + Send)) -> String {
    let text = why.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| why.downcast_ref::<&str>().copied());
    text.unwrap_or("a check failed without saying why").into()
}

fn fail(case: &AnyObject, why: &str) {
    const ASSERTION: NSInteger = 0;
    let why = NSString::from_str(why);
    // SAFETY: XCTIssue's initializer and XCTestCase's method, with what they expect.
    unsafe {
        let issue: Allocated<AnyObject> = msg_send![class!(XCTIssue), alloc];
        let issue: Retained<AnyObject> =
            msg_send![issue, initWithType: ASSERTION, compactDescription: &*why];
        let () = msg_send![case, recordIssue: &*issue];
    }
}

/// Opens the app and waits for a text. `AULORA_LOOK_FOR` names another one, which isn't
/// there, to see that this can fail.
fn probe() {
    let wanted = std::env::var("AULORA_LOOK_FOR").unwrap_or_else(|_| "Ready".into());
    let app = NSString::from_str("dev.spwnd.aulora.probe");
    let text = NSString::from_str(&wanted);
    // SAFETY: XCUIApplication and its queries, with what they expect, on the main thread.
    let found: bool = unsafe {
        let new: Allocated<AnyObject> = msg_send![class!(XCUIApplication), alloc];
        let app: Retained<AnyObject> = msg_send![new, initWithBundleIdentifier: &*app];
        let () = msg_send![&*app, launch];
        let texts: Retained<AnyObject> = msg_send![&*app, staticTexts];
        let element: Retained<AnyObject> = msg_send![&*texts, objectForKeyedSubscript: &*text];
        msg_send![&*element, waitForExistenceWithTimeout: 20.0_f64]
    };
    assert!(found, "the app doesn't show “{wanted}”");
}
