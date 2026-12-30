//! Notices of the system. `aulora-screens` decides which there are and what they say. This shows
//! them, finds out where a touch on one leads, and says where Apple finds this phone.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::BTreeMap,
    fs, mem,
    path::PathBuf,
    ptr::NonNull,
    sync::{Mutex, MutexGuard, PoisonError},
};

use aulora_api::{
    Id,
    notifications::{PushKind, PushTarget},
};
use aulora_client_notices::Notice;
use aulora_screens::{
    Client,
    alerts::{Alert, Allowed, ReminderFile, Reminders, Version, is_left_over},
};
use aulora_ui_uikit::turn;
use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::{
    AnyThread, MainThreadMarker, define_class, msg_send,
    rc::Retained,
    runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_foundation::{NSArray, NSDate, NSDictionary, NSError, NSString};
use objc2_ui_kit::{
    UIApplication, UIApplicationOpenNotificationSettingsURLString, UIBackgroundFetchResult,
};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNNotificationTrigger, UNTimeIntervalNotificationTrigger,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::{app, gate, shared};

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and no Drop here.
    #[unsafe(super(NSObject))]
    #[name = "AuloraNotices"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// The app is in front. What came with a push it knows by itself, and decides anew.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn comes(
            &self,
            _: &UNUserNotificationCenter,
            notification: &UNNotification,
            show: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let along = notification.request().content().userInfo();
            let pushed =
                shared::push(&along).is_some() || shared::text(&along, shared::PUSHED).is_some();
            show.call((if pushed {
                UNNotificationPresentationOptions::empty()
            } else {
                UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound
            },));
        }

        /// Someone touched one, perhaps so that the app starts.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn touched(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let along = response.notification().request().content().userInfo();
            let own = shared::text(&along, shared::ID);
            let place = shared::text(&along, shared::PLACE);
            let push = shared::push(&along);
            on_main(move |mtm| {
                app::start(mtm);
                gate::by_hand(|| {
                    app::tell(|client, now| match (own, push) {
                        (Some(id), _) => {
                            let place = place.and_then(|text| serde_json::from_str(&text).ok());
                            client.tapped(&id, place, now)
                        }
                        (None, Some((server, wake))) => {
                            client.tapped_push(&server, Id::new(wake), now)
                        }
                        (None, None) => vec![],
                    });
                });
            });
            done.call(());
        }
    }
);

/// iOS says most of this in a thread of its own.
fn on_main(then: impl FnOnce(MainThreadMarker) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            then(mtm);
        }
    });
}

/// Before the app has finished its start, or iOS forgets the touch that started it.
pub fn begin() {
    thread_local! {
        /// The system holds it weakly.
        static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
    }
    DELEGATE.with(|own| {
        let delegate = own.get_or_init(|| {
            let new = Delegate::alloc().set_ivars(());
            // SAFETY: NSObject's initializer.
            unsafe { msg_send![super(new), init] }
        });
        let center = UNUserNotificationCenter::currentNotificationCenter();
        center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    });
}

/// Asks iOS whether the app may show notices.
pub fn look() {
    let found = RcBlock::new(|settings: NonNull<UNNotificationSettings>| {
        // SAFETY: valid for the whole call.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let allowed = match status {
            UNAuthorizationStatus::NotDetermined => Allowed::NotAsked,
            UNAuthorizationStatus::Denied => Allowed::No,
            _ => Allowed::Yes,
        };
        on_main(move |_| app::tell(|client, now| client.allowed(allowed, now)));
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getNotificationSettingsWithCompletionHandler(&found);
}

/// Where Apple finds this phone, or nothing if it couldn't say.
pub fn found(token: Option<Vec<u8>>) {
    let token: Option<String> =
        token.map(|bytes| bytes.iter().map(|byte| format!("{byte:02x}")).collect());
    app::tell(|client, now| client.reachable_at(token.map(|token| PushTarget::Ios { token }), now));
}

/// The process for pushes looks whether somebody is still signed in right before iOS gets its text.
/// By then that text is on the screen, if it came just before they left.
const LATE: u64 = 3_000;
/// iOS gives thirty seconds for a silent push.
const PATIENCE: u64 = 25_000;
/// iOS takes a notice away in a thread of its own, and stops the app as soon as it is told that
/// everything is done.
const A_MOMENT: u64 = 500;

type Told = DynBlock<dyn Fn(UIBackgroundFetchResult)>;

/// A silent push that iOS waits for.
struct Silent {
    number: u64,
    wake: Option<Id>,
    told: RcBlock<dyn Fn(UIBackgroundFetchResult)>,
}

thread_local! {
    static SILENT: RefCell<Vec<Silent>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<u64> = const { Cell::new(0) };
}

/// A push that nobody sees: something that this phone may still show is over. iOS may have started
/// the app only for this, without a window.
pub fn silent(about: &NSDictionary, told: &Told, mtm: MainThreadMarker) {
    let kind = shared::push_kind(about);
    let is_silent = kind
        .as_deref()
        .and_then(PushKind::named)
        .is_some_and(PushKind::is_silent);
    let push = shared::push(about).filter(|_| is_silent);
    let (Some(kind), Some((server, wake))) = (kind, push) else {
        // The process for pushes has those with a text.
        return told.call((UIBackgroundFetchResult::NoData,));
    };
    let (number, wake) = (LAST.get() + 1, Id::new(wake));
    LAST.set(number);
    let waits = Silent {
        number,
        wake: wake.clone(),
        told: told.copy(),
    };
    SILENT.with_borrow_mut(|all| all.push(waits));
    turn::pause(PATIENCE, number, end);
    app::pushed(&server, wake, &kind, mtm);
}

/// The client is done with this push.
fn done(wake: Option<&Id>) {
    let numbers: Vec<u64> = SILENT.with_borrow(|all| {
        let own = all.iter().filter(|own| own.wake.as_ref() == wake);
        own.map(|own| own.number).collect()
    });
    for number in numbers {
        turn::pause(A_MOMENT, number, end);
    }
}

/// Tells iOS once that this one is over, also if nobody has answered.
fn end(number: u64) {
    let own = SILENT.with_borrow_mut(|all| {
        let at = all.iter().position(|own| own.number == number)?;
        Some(all.swap_remove(at))
    });
    if let Some(own) = own {
        own.told.call((UIBackgroundFetchResult::NewData,));
    }
}

pub struct Notices {
    files: shared::Files,
    /// The other process may have left something.
    reads: Cell<bool>,
    /// What the client got of that and has not saved yet, by account.
    taken: RefCell<BTreeMap<String, String>>,
}

impl Notices {
    /// `own` is a folder of the app, for a build without the group.
    pub fn new(own: PathBuf) -> Self {
        let folder = shared::folder().unwrap_or(own);
        // Without it, everything works until the app ends.
        let _ = fs::create_dir_all(&folder);
        Self {
            files: shared::Files(folder),
            reads: Cell::new(true),
            taken: RefCell::default(),
        }
    }

    pub fn folder(&self) -> &PathBuf {
        &self.files.0
    }

    pub fn kept(&self) -> Option<String> {
        shared::kept(&self.files.0).read()
    }

    /// The reminders that iOS may have from an earlier run.
    pub fn reminders(&self) -> Reminders {
        ReminderFile::new(&self.files.0).read()
    }

    /// Whether the list is in its file, see [`Client::listed`].
    pub fn list(&self, text: &str) -> bool {
        ReminderFile::new(&self.files.0).write(text)
    }

    /// The app came to the front.
    pub fn comes(&self) {
        self.reads.set(true);
    }

    /// Takes over what the other process left, once the accounts are here, and drops the files of
    /// those that aren't any more.
    pub fn take_over(
        &self,
        client: &mut Client,
        now: aulora_account::Now,
    ) -> Vec<aulora_account::Do> {
        let Some(owners) = client.owners().filter(|_| self.reads.take()) else {
            return vec![];
        };
        self.purge(&owners);
        let mut out = vec![];
        for owner in owners {
            let Ok(text) = fs::read_to_string(self.files.of_pushes(&owner)) else {
                continue;
            };
            let mut taken = self.taken.borrow_mut();
            if taken.get(&owner) != Some(&text) {
                out.extend(client.reopened(&owner, &text, now));
                taken.insert(owner, text);
            }
        }
        out
    }

    /// Deletes the files of everybody but these.
    pub fn purge(&self, owners: &[String]) {
        self.taken
            .borrow_mut()
            .retain(|owner, _| owners.contains(owner));
        let there = fs::read_dir(&self.files.0).into_iter().flatten().flatten();
        for file in there {
            let name = file.file_name().to_string_lossy().into_owned();
            // Also one of which the app or the other process wrote only a part.
            let name = name.strip_suffix(".part").unwrap_or(&name);
            let owner = name.strip_prefix("push-").or(name.strip_prefix("app-"));
            if owner.is_some_and(|owner| !owners.iter().any(|own| own == owner)) {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    /// What the other process left for this account is in its store.
    fn took_in(&self, owner: &str) {
        let file = self.files.of_pushes(owner);
        let taken = self.taken.borrow_mut().remove(owner);
        // Another push may have come since. That one is for the next time.
        if taken.is_some() && fs::read_to_string(&file).ok() == taken {
            let _ = fs::remove_file(file);
        }
    }

    /// Whether the text is in the file, see [`Client::kept_notices`].
    pub fn keep(&self, text: &str) -> bool {
        shared::kept(&self.files.0).write(text)
    }

    /// Everything that the client wants of the system.
    pub fn carry_out(&self, alert: Alert, mtm: MainThreadMarker) {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        match alert {
            Alert::Hide(id) => hide(&center, id),
            Alert::HideAll(begins) => {
                hide_those(move |id| id.starts_with(&begins));
                turn::pause(LATE, 0, sweep);
            }
            Alert::HideOthers(begins) => hide_those(move |id| is_left_over(id, &begins)),
            Alert::Look => compare(),
            Alert::Show(notice) => show(&center, &notice, None),
            Alert::Later(at, notice) => {
                // It counts the time that passes, and takes nothing that is over.
                let left = (at as f64 / 1000. - NSDate::date().timeIntervalSince1970()).max(1.);
                let then =
                    UNTimeIntervalNotificationTrigger::triggerWithTimeInterval_repeats(left, false);
                let then: &UNNotificationTrigger = &then;
                show(&center, &notice, Some((at, then)));
            }
            Alert::TakeBack(id) => {
                let own = NSString::from_str(&id);
                center.removePendingNotificationRequestsWithIdentifiers(&NSArray::from_slice(&[
                    &*own,
                ]));
                hide(&center, id);
            }
            Alert::Badge(badge) => {
                let count = usize::try_from(badge.count).unwrap_or_default();
                center.setBadgeCount_withCompletionHandler(count.cast_signed(), None);
            }
            Alert::AskPermission => {
                let answered = RcBlock::new(|_: Bool, _: *mut NSError| look());
                center.requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert
                        | UNAuthorizationOptions::Badge
                        | UNAuthorizationOptions::Sound,
                    &answered,
                );
            }
            Alert::OpenSettings => {
                // SAFETY: a constant since iOS 16.
                let page = unsafe { UIApplicationOpenNotificationSettingsURLString };
                app::open_settings(&page.to_string(), mtm);
            }
            // The app's delegate hears the answer.
            Alert::FindAddress => {
                UIApplication::sharedApplication(mtm).registerForRemoteNotifications();
            }
            Alert::DropAddress => {
                UIApplication::sharedApplication(mtm).unregisterForRemoteNotifications();
            }
            Alert::TookIn { owner } => self.took_in(&owner),
            Alert::Ledger { owner, text } => shared::write(&self.files.of_app(&owner), &text),
            // The app does these itself.
            Alert::Keep(_) | Alert::List(_) => {}
            // The other process gets all pushes but the silent ones.
            Alert::Done(wake, _) => done(wake.as_ref()),
            // Only Apple wakes an iPhone.
            Alert::Register(_) | Alert::Unregister(_) => {}
        }
    }
}

/// Now, or as a reminder at that moment.
fn show(
    center: &UNUserNotificationCenter,
    notice: &Notice,
    later: Option<(i64, &UNNotificationTrigger)>,
) {
    let content = UNMutableNotificationContent::new();
    let id = NSString::from_str(&notice.id);
    let request =
        |then| UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, then);
    let Some((at, then)) = later else {
        shared::fill(&content, notice, None);
        // If iOS refuses it, For you still has it.
        return center.addNotificationRequest_withCompletionHandler(&request(None), None);
    };
    let one = Version::of(at, notice);
    let which = format!("{} {}", one.at, one.mark);
    shared::fill(&content, notice, Some((shared::REMINDER, which.as_str())));
    let told = RcBlock::new(move |error: *mut NSError| answered(one.clone(), error.is_null()));
    center.addNotificationRequest_withCompletionHandler(&request(Some(then)), Some(&told));
}

fn sweep(_: u64) {
    app::tell(Client::sweep);
}

/// What iOS said about the reminders that it got, until the main thread takes it.
static ANSWERS: Mutex<Vec<(Version, bool)>> = Mutex::new(Vec::new());

fn answers() -> MutexGuard<'static, Vec<(Version, bool)>> {
    ANSWERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// iOS answers for each of them by itself, in a thread of its own. The app looks at all of them at
/// once, because each look writes a file.
fn answered(one: Version, is_there: bool) {
    let is_first = {
        let mut all = answers();
        all.push((one, is_there));
        all.len() == 1
    };
    if is_first {
        on_main(|_| {
            let all = mem::take(&mut *answers());
            app::tell(|client, now| {
                for (one, is_there) in &all {
                    client.reminded(one, *is_there, now);
                }
                vec![]
            });
        });
    }
}

/// iOS shows a reminder at its moment without asking anybody. So the client compares what iOS still
/// has with its list: that list may have been lost, or the app ended before iOS heard of a change.
fn compare() {
    let waiting = RcBlock::new(|all: NonNull<NSArray<UNNotificationRequest>>| {
        // SAFETY: valid for the whole call.
        let all = unsafe { all.as_ref() };
        // One without a trigger is about to be shown.
        let all = all.to_vec().into_iter();
        let all = all.filter(|one| one.trigger().is_some());
        let waits = all.map(|one| {
            let own = shared::reminder(&one.content().userInfo());
            // Only reminders wait. One that doesn't say which it is fits nothing in the list.
            own.unwrap_or_else(|| Version {
                id: one.identifier().to_string(),
                at: 0,
                mark: 0,
            })
        });
        let waits: Vec<Version> = waits.collect();
        // Afterwards, so that one whose moment comes just now is in one of the two.
        let there = RcBlock::new(move |all: NonNull<NSArray<UNNotification>>| {
            // SAFETY: valid for the whole call.
            let all = unsafe { all.as_ref() }.to_vec().into_iter();
            let own = all.map(|one| one.request().content().userInfo());
            let shown: Vec<Version> = own.filter_map(|own| shared::reminder(&own)).collect();
            let waits = waits.clone();
            on_main(move |_| {
                app::tell(|client, now| client.system_has(&waits, &shown, now));
            });
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getDeliveredNotificationsWithCompletionHandler(&there);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getPendingNotificationRequestsWithCompletionHandler(&waiting);
}

/// Those that came with a push have a name of Apple's, and ours comes along with them.
fn hide(center: &UNUserNotificationCenter, id: String) {
    let own = NSString::from_str(&id);
    center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_slice(&[&*own]));
    hide_those(move |one| one == id);
}

/// Looks at our own names of all that iOS shows.
fn hide_those(is_gone: impl Fn(&str) -> bool + 'static) {
    let there = RcBlock::new(move |all: NonNull<NSArray<UNNotification>>| {
        // SAFETY: valid for the whole call.
        let all = unsafe { all.as_ref() };
        let gone: Vec<Retained<NSString>> = all
            .to_vec()
            .into_iter()
            .map(|one| one.request())
            .filter(|one| {
                let along = one.content().userInfo();
                shared::text(&along, shared::ID).is_some_and(|id| is_gone(&id))
            })
            .map(|one| one.identifier())
            .collect();
        if !gone.is_empty() {
            UNUserNotificationCenter::currentNotificationCenter()
                .removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&gone));
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getDeliveredNotificationsWithCompletionHandler(&there);
}
