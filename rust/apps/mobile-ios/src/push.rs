//! The process that iOS starts beside the app for each push. It asks the server what the push is
//! about, and hands iOS the text to show. It has half a minute. If anything fails, iOS shows the
//! text without content that the push has.
//!
//! It reads the sign-ins and never changes them, and it can't open an account's store.

use std::{
    ffi::{c_char, c_int},
    ptr::NonNull,
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::Duration,
};

use aulora_account::{
    Saved, Unopened, thread as network,
    thread::{Net, Vault as _},
};
use aulora_api::{Id, identity::Device};
use aulora_client_notices::Outcome;
use aulora_screens::apart::Apart;
use block2::{DynBlock, RcBlock};
use objc2::{ClassType, DefinedClass, define_class, msg_send, rc::Retained};
use objc2_foundation::{NSMutableCopying as _, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNMutableNotificationContent, UNNotificationContent, UNNotificationInterruptionLevel,
    UNNotificationRequest, UNNotificationServiceExtension,
};

use crate::{app::VERSION, keychain::Keychain, shared, trust::AppleTrust, vault::Item as _};

/// iOS gives thirty seconds, and ends the process after that.
const PATIENCE: u64 = 25_000;

type Hand = RcBlock<dyn Fn(NonNull<UNNotificationContent>)>;

/// What iOS waits for.
struct Waiting {
    content: Retained<UNMutableNotificationContent>,
    hand: Hand,
}

// SAFETY: only one thread has it at a time, because it is taken out of a lock, and iOS takes the
// answer from any thread.
unsafe impl Send for Waiting {}

type Slot = Arc<Mutex<Option<Waiting>>>;

define_class!(
    // SAFETY: the class is made for subclasses, and has no Drop here.
    #[unsafe(super(UNNotificationServiceExtension))]
    #[name = "AuloraPush"]
    #[ivars = Slot]
    struct Push;

    impl Push {
        #[unsafe(method_id(init))]
        fn init(this: objc2::rc::Allocated<Self>) -> Option<Retained<Self>> {
            let this = this.set_ivars(Slot::default());
            // SAFETY: the parent's own initializer.
            unsafe { msg_send![super(this), init] }
        }

        #[unsafe(method(didReceiveNotificationRequest:withContentHandler:))]
        fn received(
            &self,
            request: &UNNotificationRequest,
            hand: &DynBlock<dyn Fn(NonNull<UNNotificationContent>)>,
        ) {
            let push = shared::push(&request.content().userInfo());
            let waiting = Waiting {
                content: request.content().mutableCopy(),
                hand: hand.copy(),
            };
            let slot = self.ivars().clone();
            put(&slot, waiting);
            let Some((server, wake)) = push else {
                return finish(&slot, &Outcome::Unreachable);
            };
            let own = slot.clone();
            let started = thread::Builder::new().spawn(move || {
                let outcome = ask(&server, Id::new(wake)).unwrap_or(Outcome::Unreachable);
                finish(&own, &outcome);
            });
            if started.is_err() {
                finish(&slot, &Outcome::Unreachable);
            }
        }

        #[unsafe(method(serviceExtensionTimeWillExpire))]
        fn expires(&self) {
            finish(self.ivars(), &Outcome::Unreachable);
        }
    }

    unsafe impl NSObjectProtocol for Push {}
);

fn put(slot: &Slot, waiting: Waiting) {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    *slot = Some(waiting);
}

/// Hands iOS what to show, once.
fn finish(slot: &Slot, outcome: &Outcome) {
    let waiting = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(Waiting { content, hand }) = waiting else {
        return;
    };
    match outcome {
        Outcome::Shown(notice) => shared::fill(&content, notice, Some((shared::PUSHED, "yes"))),
        // It was read or shown already, or this phone is quiet now. iOS shows something for each
        // push, so that is as little as there can be.
        Outcome::Nothing => {
            content.setTitle(&NSString::from_str("Aulora"));
            content.setBody(&NSString::from_str("Open Aulora to see what is new."));
            content.setSound(None);
            content.setInterruptionLevel(UNNotificationInterruptionLevel::Passive);
        }
        // The text of the push stays.
        Outcome::Unreachable => {}
    }
    let content: &UNNotificationContent = &content;
    hand.call((NonNull::from(content),));
}

/// The sign-ins as the app wrote them, without whoever has left since: the keychain can still have
/// them. Whatever comes of them here, only the app changes them.
struct Borrowed;

impl network::Vault for Borrowed {
    fn read(&mut self) -> Result<Saved, Unopened> {
        let found = Keychain.read().map_err(|_| Unopened::Busy)?;
        let Some(data) = found else {
            return Ok(Saved::default());
        };
        let saved: Saved = serde_json::from_slice(&data).map_err(|_| Unopened::Lost)?;
        let here = shared::here().ok_or(Unopened::Busy)?;
        // The sheet for signing in belongs to the app.
        Ok(Saved {
            visit: None,
            ..here.only(saved)
        })
    }

    fn write(&mut self, _: &Saved) -> bool {
        true
    }

    fn has(&self, _: &Id) -> bool {
        true
    }
}

/// What the push is about. Nothing if this process can't find out.
fn ask(server: &str, wake: Option<Id>) -> Option<Outcome> {
    let folder = shared::folder()?;
    // iOS keeps the keychain when someone deletes the app, and not this file. One that is there
    // and can't be read shows the least.
    let kept = shared::kept(&folder).read()?;
    let (told, news) = mpsc::channel();
    let net = Net::start(
        VERSION,
        format!("Aulora/{VERSION} (iOS)"),
        || Borrowed,
        AppleTrust::new,
        move || told.send(()).is_ok(),
    )
    .ok()?;
    let device = Device {
        name: "iPhone".into(),
        platform: "ios".into(),
    };
    let start = shared::now();
    let end = start.ticks + PATIENCE;
    let (mut apart, mut todo) = Apart::new(
        (device, shared::CHANCE),
        (&kept, shared::zone()),
        shared::Files(folder.clone()),
        (server, wake),
        start,
    );
    loop {
        for order in todo {
            net.order(order);
        }
        if let Some(outcome) = apart.outcome() {
            // Somebody can have signed out meanwhile, or chosen to show less. The app hides what is
            // there by then, and couldn't hide this any more.
            let (saved, kept) = (Borrowed.read().ok(), shared::kept(&folder).read());
            return Some(apart.still(outcome, (saved.as_ref(), kept.as_deref())));
        }
        let now = shared::ticks();
        if now >= end {
            return None;
        }
        let next = apart.wake().map_or(end, |at| at.clamp(now, end));
        // It also ends when the time is over.
        let _ = news.recv_timeout(Duration::from_millis(next - now));
        todo = net
            .events()
            .into_iter()
            .flat_map(|event| apart.handle(event, shared::now()))
            .collect();
        todo.extend(apart.tick(shared::now()));
    }
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn NSExtensionMain(argc: c_int, argv: *mut *mut c_char) -> c_int;
    fn _NSGetArgc() -> *mut c_int;
    fn _NSGetArgv() -> *mut *mut *mut c_char;
}

/// Never returns before iOS ends the process.
pub fn main() {
    // Push.plist names the class, so it has to be there before iOS looks it up.
    let _ = Push::class();
    // SAFETY: what the process was started with, which stays valid for as long as it runs.
    unsafe { NSExtensionMain(*_NSGetArgc(), *_NSGetArgv()) };
}
