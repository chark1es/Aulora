//! Notices on a phone. `aulora-client-notices` decides what is said, and [`Reach`] whether a
//! server can wake this phone. Here both meet the accounts and what is on screen.
//!
//! An app switches them on with [`Client::use_notices`], and then does what
//! [`Client::alerts`] says, after every call.

mod ahead;
mod kept;
mod listed;

use std::{
    collections::{BTreeMap, BTreeSet},
    mem,
};

use aulora_account::{Account, Accounts, Do, Now, Told};
use aulora_api::{
    Id,
    access::Section,
    calls::DeclineCall,
    notifications::{PushKind, PushTarget},
};
use aulora_api_client::News;
use aulora_client_notices::{
    Badge, Choices, Cue, Edit, Inbox, Kind, Notice, Notices, Outcome, Place, Settings, Sounds,
    Step, View as Front,
};
use serde_json::Value;

use self::kept::Memory;
pub(crate) use self::kept::chosen;
pub use self::{
    kept::KeptFile,
    listed::{ReminderFile, Reminders, Version, mark},
};
pub use crate::reach::Allowed;
use crate::{
    Client, Pane, board,
    calling::Act,
    chat::Room,
    drive, lasting,
    reach::Reach,
    rooms::Errand,
    sections::is_there,
    services,
    unified::{Registration, Waking},
    view::{Action, Row},
};

/// What an app has to do with the system's notices, in this order.
#[derive(Debug, PartialEq)]
pub enum Alert {
    /// Take away the notice with this [`Notice::id`], if it is there.
    Hide(String),
    /// Show it. Give the system its `id` and its `place` along, for [`Client::tapped`].
    Show(Box<Notice>),
    /// Show it at this moment, in Unix milliseconds of this phone, also if the app is stopped by
    /// then. A system may do so up to ten minutes early. One with the same ID replaces the one
    /// before. Once it is due, leave it alone, also if the system is late, but don't show it
    /// after [`Notice::until`]. A touch on it leads to [`Client::tapped`] as well. If the app itself
    /// is what shows it then, it asks the [`ReminderFile`] first whether it still may.
    ///
    /// Tell [`Client::reminded`] once the system has it for good, or has refused it.
    Later(i64, Box<Notice>),
    /// Forget what [`Alert::Later`] gave with this [`Notice::id`], and hide it if it is there. Tell
    /// [`Client::taken_back`] once that is done.
    TakeBack(String),
    /// An account is gone from this phone. Hide every notice whose ID begins with this, also
    /// those from an earlier run or from the process for pushes, and delete the files of accounts
    /// that aren't in [`Client::owners`].
    HideAll(String),
    /// The app has started or comes to the front, and the accounts are here. Hide every notice that
    /// [`is_left_over`] with what this has, which is how the IDs of all others begin. The app can
    /// have ended before an account that is gone was hidden, or a push was still on its way.
    HideOthers(Vec<String>),
    /// Only on an iPhone, which shows reminders without asking anybody: tell
    /// [`Client::system_has`] which of them it has.
    Look,
    /// Write this into the [`ReminderFile`] at once, and tell [`Client::listed`] whether that worked.
    /// The reminders wait for that, so ask for [`Client::alerts`] again afterwards.
    List(String),
    /// What came of [`Client::woken`]. If it was shown, that is an [`Alert::Show`] too. If the
    /// system insists on something for every push, say only that there is something.
    Done(Option<Id>, Outcome),
    /// The number on the app's icon.
    Badge(Badge),
    /// Bring the system's question, and tell the answer with [`Client::allowed`].
    AskPermission,
    /// Open the system's settings for the notices of this app.
    OpenSettings,
    /// Ask Apple or Google where they find this phone, and tell it with [`Client::reachable_at`].
    FindAddress,
    /// Tell them that nothing should come any more.
    DropAddress,
    /// Only on Android: ask this distributor for an address, and tell what it says with
    /// [`Client::distributor_said`].
    Register(Registration),
    /// Tell it that nothing should come any more.
    Unregister(Registration),
    /// Write this into the [`KeptFile`], for [`Client::use_notices`] at the next start, and tell
    /// [`Client::kept_notices`] whether that worked. On an iPhone the process for pushes reads it
    /// too. It has nothing that somebody wrote.
    Keep(String),
    /// Only on an iPhone: put this into the file for that process, in place of what was there.
    /// The name is the account's own.
    Ledger { owner: String, text: String },
    /// Only on an iPhone: what the app gave to [`Client::reopened`] for this account is in its
    /// store now. Delete the file, unless there is something newer in it.
    TookIn { owner: String },
}

const TRIAL: &str = "trial";
/// How long a phone tries to get into a call that someone answered, or to decline one.
const PATIENCE: u64 = 20_000;
/// When to try again to write down what someone chose.
const WRITE_AGAIN: u64 = 30_000;

/// Something that someone touched before the accounts were here.
enum Touch {
    /// One of our notices.
    Notice(String, Option<Place>),
    /// A text without content, which the system showed for a push by itself.
    Push(String, Option<Id>),
    /// The button of a call that rings.
    Decline(String, Option<Place>),
    /// The other one, and until when it is worth getting into the call.
    Answer(String, Option<Place>, u64),
}

/// A push, while its accounts look for what it is about. Several can be signed in on one server, and
/// it doesn't say whom it is for.
struct Asked {
    wake: Option<Id>,
    /// So many haven't answered.
    left: usize,
    outcome: Outcome,
}

impl Asked {
    /// One has answered. Returns what came of the push once nobody can know more.
    fn hear(&mut self, outcome: Outcome) -> Option<Outcome> {
        self.left = self.left.saturating_sub(1);
        // If one couldn't be reached, there may be something.
        let knows_more = matches!(
            (&self.outcome, &outcome),
            (Outcome::Shown(_), _) | (Outcome::Unreachable, Outcome::Nothing)
        );
        if !knows_more {
            self.outcome = outcome;
        }
        // Also after a notice, because the same message can be for two of them.
        (self.left == 0).then(|| self.outcome.clone())
    }
}

/// The notice for a call that rings.
struct Rang {
    call: Id,
    /// As the rules want it, with its sound if it has one.
    notice: Notice,
    /// The system has it without the sound. See [`Client::silences_ring`].
    is_silent: bool,
}

pub(crate) struct Alerts {
    notices: Notices,
    rings: Vec<Rang>,
    reach: Reach,
    later: bool,
    /// As in [`Memory`].
    has_sounds_of_1x: bool,
    /// The same when the app started, so it is on the disk.
    had_sounds_of_1x: bool,
    kept: Memory,
    /// It couldn't be written. When to try again.
    unkept: Option<u64>,
    /// What someone chose can't be read any more, so everything shows the least until they choose
    /// again.
    is_lost: bool,
    /// The reminders as they should be, and what the system got of them since the start.
    reminders: Reminders,
    given: BTreeMap<String, (i64, Notice)>,
    /// What the file has. Nothing if it couldn't be written, and then it is gone.
    listed: Option<Reminders>,
    /// What the app is writing into it now.
    listing: Option<Reminders>,
    /// When to try again.
    unlisted: Option<u64>,
    /// What the system gets once the file has it.
    held: Vec<Alert>,
    /// The reminders that it is to get and hasn't confirmed.
    flying: BTreeSet<String>,
    is_iphone: bool,
    /// Notices of those who left may still be there.
    sweeps: bool,
    /// Something happened that they may depend on.
    looks: bool,
    out: Vec<Alert>,
    front: Vec<Front>,
    /// The accounts whose list is open.
    lists: Vec<u64>,
    badge: Option<Badge>,
    wake: Option<u64>,
    touched: Vec<Touch>,
    /// Pushes from before the accounts were here, and whether they are silent.
    pushes: Vec<(String, Option<Id>, bool)>,
    /// The pushes that not every account has answered yet.
    asked: Vec<Asked>,
    /// Whoever answers a call gets into it as soon as this phone knows that it rings: the account,
    /// the call, and until when that is worth it. Only what they do about calls changes it.
    joins: Option<(u64, Id, u64)>,
    /// The app is connected only to say that someone declined calls: the operations, and until
    /// when it tries each.
    lingers: Vec<(Id, u64)>,
    /// Someone touched the text for this push, and waits to get there.
    going: Option<Id>,
}

impl Alerts {
    fn hide(&mut self, id: String) {
        // What was never shown needs no flash.
        self.out
            .retain(|own| !matches!(own, Alert::Show(notice) if notice.id == id));
        self.rings.retain(|rang| rang.notice.id != id);
        self.out.push(Alert::Hide(id));
    }
}

impl Client {
    /// Switches notices on, before anything has happened. `kept` is what [`Alert::Keep`] had
    /// last, and `zone` is how many minutes the local time is ahead of UTC.
    pub fn use_notices(&mut self, kept: Option<&str>, zone: i32) {
        let (kept, is_lost) = Memory::read(kept);
        self.alerts = Some(Alerts {
            notices: Notices::new(kept.settings.clone(), zone),
            rings: vec![],
            reach: Reach::new(kept.known.clone(), kept.unified.clone()),
            later: kept.later,
            has_sounds_of_1x: kept.has_sounds_of_1x,
            had_sounds_of_1x: kept.has_sounds_of_1x,
            reminders: Reminders::default(),
            given: BTreeMap::new(),
            listed: Some(Reminders::default()),
            listing: None,
            unlisted: None,
            held: vec![],
            flying: BTreeSet::new(),
            is_iphone: self.is_iphone,
            sweeps: true,
            looks: true,
            kept,
            unkept: None,
            is_lost,
            out: vec![],
            front: vec![],
            lists: vec![],
            badge: None,
            wake: None,
            touched: vec![],
            pushes: vec![],
            asked: vec![],
            joins: None,
            lingers: vec![],
            going: None,
        });
    }

    /// The reminders that an earlier run gave to the system, from the [`ReminderFile`]. Call it right
    /// after [`Client::use_notices`].
    pub fn use_reminders(&mut self, kept: Reminders) {
        if let Some(alerts) = &mut self.alerts {
            alerts.take_up(kept);
        }
    }

    /// What to do with the system's notices. Ask after every call.
    pub fn alerts(&mut self) -> Vec<Alert> {
        let alerts = self.alerts.as_mut();
        alerts.map_or_else(Vec::new, |own| mem::take(&mut own.out))
    }

    // What the system says.

    /// Whether the system lets the app show notices. Tell it at every start and whenever the
    /// app comes to the front, because someone may have changed it.
    pub fn allowed(&mut self, allowed: Allowed, now: Now) -> Vec<Do> {
        self.reaches(now, |reach| reach.allowed = allowed)
    }

    /// Something is another way about how this phone is reached.
    pub(crate) fn reaches(&mut self, now: Now, change: impl FnOnce(&mut Reach)) -> Vec<Do> {
        if let Some(alerts) = &mut self.alerts {
            change(&mut alerts.reach);
            alerts.looks = true;
        }
        self.after(vec![], now)
    }

    /// What wakes this phone, for the settings of this account. Nothing where only the system
    /// can.
    pub(crate) fn waking(&self, account: u64) -> Option<Waking> {
        self.alerts.as_ref()?.reach.waking(account)
    }

    /// Where Apple or Google find this phone. Also tell another one that comes by itself.
    /// Nothing if it couldn't be found out: then it is asked for again later.
    pub fn reachable_at(&mut self, address: Option<PushTarget>, now: Now) -> Vec<Do> {
        if let Some(alerts) = &mut self.alerts {
            alerts.reach.found(address, now);
        }
        self.after(vec![], now)
    }

    /// A notice that came of a push already, while other accounts still look.
    pub(crate) fn found_so_far(&self) -> Option<Outcome> {
        let asked = self.alerts.iter().flat_map(|alerts| &alerts.asked);
        let mut all = asked.map(|asked| &asked.outcome);
        let shown = all.find(|outcome| matches!(outcome, Outcome::Shown(_)));
        shown.cloned()
    }

    /// The local time is another one.
    pub fn zone(&mut self, minutes: i32, now: Now) -> Vec<Do> {
        let out = self.drive(now, |notices, accounts| {
            notices.zone(accounts, minutes, now)
        });
        self.after(out, now)
    }

    /// A push came, with the `serverId`, the `messageId` and the `kind` in it. [`Alert::Done`]
    /// says what came of it, once every account that it can be for has looked. It needs no window
    /// and no live connection.
    ///
    /// A silent one says that something is over that this phone may still show. That is an
    /// [`Alert::Hide`], and never anything that somebody sees or hears.
    pub fn pushed(
        &mut self,
        server: &str,
        wake: Option<Id>,
        kind: Option<&str>,
        now: Now,
    ) -> Vec<Do> {
        let kind = kind.and_then(PushKind::named);
        let is_silent = kind.is_some_and(PushKind::is_silent);
        self.push_came(server, wake, is_silent, now)
    }

    pub(crate) fn woken(&mut self, server: &str, wake: Option<Id>, now: Now) -> Vec<Do> {
        self.push_came(server, wake, false, now)
    }

    fn push_came(&mut self, server: &str, wake: Option<Id>, is_silent: bool, now: Now) -> Vec<Do> {
        let Some(alerts) = &mut self.alerts else {
            return vec![];
        };
        if !self.accounts.is_ready() {
            alerts.pushes.push((server.to_owned(), wake, is_silent));
            return vec![];
        }
        let numbers = alerts.reach.whose(&self.accounts, server);
        if numbers.is_empty() {
            alerts.out.push(Alert::Done(wake, Outcome::Nothing));
            return vec![];
        }
        // The same push can come twice.
        match alerts.asked.iter_mut().find(|asked| asked.wake == wake) {
            Some(asked) => asked.left += numbers.len(),
            None => alerts.asked.push(Asked {
                wake: wake.clone(),
                left: numbers.len(),
                outcome: Outcome::Nothing,
            }),
        }
        let mut out = vec![];
        for number in numbers {
            let wake = wake.clone();
            out.extend(self.drive(now, |notices, accounts| {
                if is_silent {
                    notices.hushed(accounts, number, wake, now)
                } else {
                    notices.woken(accounts, number, wake, now)
                }
            }));
        }
        self.after(out, now)
    }

    /// Somebody comes back to the app. Whatever is over by now goes, as after a silent push: one
    /// can get lost, and none comes during a pause.
    pub(crate) fn look_at_over(&mut self, now: Now) -> Vec<Do> {
        self.drive(now, |notices, accounts| notices.came_back(accounts, now))
    }

    /// Another process may have shown something for an account that has just left. Leads to
    /// [`Alert::HideOthers`].
    pub fn sweep(&mut self, now: Now) -> Vec<Do> {
        self.owe_sweep();
        self.after(vec![], now)
    }

    /// The same as soon as anything settles and the accounts are here.
    pub(crate) fn owe_sweep(&mut self) {
        if let Some(alerts) = &mut self.alerts {
            alerts.sweeps = true;
        }
    }

    /// Someone touched one of our notices. `place` is what came with it.
    pub fn tapped(&mut self, id: &str, place: Option<Place>, now: Now) -> Vec<Do> {
        self.touch(Touch::Notice(id.to_owned(), place), now)
    }

    /// Someone answered the call that this notice is about. They get to its channel, and into
    /// the call as soon as the phone is connected and knows that it rings for them. Whoever comes
    /// too late is in the channel, and can join there. So nothing that only looks like a notice
    /// brings somebody into a call that nobody has called them to. Whatever they touch after that,
    /// it is this account that answers.
    pub fn answered(&mut self, id: &str, place: Option<Place>, now: Now) -> Vec<Do> {
        let until = now.ticks + PATIENCE;
        self.touch(Touch::Answer(id.to_owned(), place, until), now)
    }

    /// Someone doesn't want to answer it. It needs no window: the app connects for a moment, and
    /// the person is at this phone.
    pub fn declined(&mut self, id: &str, place: Option<Place>, now: Now) -> Vec<Do> {
        self.touch(Touch::Decline(id.to_owned(), place), now)
    }

    /// Whether that is still on its way to the server. The app has to go on until then.
    pub fn is_declining(&self) -> bool {
        self.alerts.as_ref().is_some_and(|alerts| {
            let waits = |touch: &Touch| matches!(touch, Touch::Decline(..));
            !alerts.lingers.is_empty() || alerts.touched.iter().any(waits)
        })
    }

    /// Someone touched a text that the system showed for a push by itself.
    pub fn tapped_push(&mut self, server: &str, wake: Option<Id>, now: Now) -> Vec<Do> {
        self.touch(Touch::Push(server.to_owned(), wake), now)
    }

    /// On an iPhone, when the app comes to the front: what the process for pushes left in the
    /// file of this account. Keep the file until [`Alert::TookIn`].
    pub fn reopened(&mut self, owner: &str, ledger: &str, now: Now) -> Vec<Do> {
        let numbers = self.rooms.accounts().into_iter();
        let own = numbers.filter(|number| self.rooms.owner(*number) == Some(owner));
        let mut out = vec![];
        for number in own.collect::<Vec<_>>() {
            out.extend(self.drive(now, |notices, accounts| {
                notices.reopened(accounts, number, ledger, now)
            }));
        }
        self.after(out, now)
    }

    /// The names of everyone who is signed in, as in [`Alert::Ledger`]. Nothing until they are
    /// here.
    pub fn owners(&self) -> Option<Vec<String>> {
        let numbers = self.rooms.accounts().into_iter();
        let names = numbers.filter_map(|number| self.rooms.owner(number).map(str::to_owned));
        self.accounts.is_ready().then(|| names.collect())
    }

    /// How the IDs of all notices of those who are signed in begin, for [`is_left_over`]. Nothing
    /// until they are here.
    pub fn begins(&self) -> Option<Vec<String>> {
        let is_ready = self.accounts.is_ready();
        is_ready.then(|| Notices::begins(&self.accounts))
    }

    /// Whether the text of [`Alert::Keep`] was written. If not, it comes again after a while, and
    /// the settings say so until then.
    pub fn kept_notices(&mut self, is_written: bool, now: Now) {
        if let Some(alerts) = &mut self.alerts {
            alerts.unkept = (!is_written).then_some(now.ticks + WRITE_AGAIN);
        }
    }

    pub(crate) fn has_unkept_notices(&self) -> bool {
        self.alerts.as_ref().is_some_and(|own| own.unkept.is_some())
    }

    pub(crate) fn has_lost_notices(&self) -> bool {
        self.alerts.as_ref().is_some_and(|own| own.is_lost)
    }

    // What someone does.

    /// What is chosen for this phone. Nothing before [`Client::use_notices`].
    pub fn notice_settings(&self) -> Option<&Settings> {
        self.alerts.as_ref().map(|own| own.notices.settings())
    }

    /// The same when someone chose it by hand. What they had chosen may be lost.
    pub(crate) fn settle_notices(&mut self, settings: Settings, now: Now) -> Vec<Do> {
        if let Some(alerts) = self.alerts.as_mut().filter(|own| own.is_lost) {
            alerts.is_lost = false;
            // Also written if it is what was taken in its place.
            alerts.unkept = Some(now.ticks);
        }
        self.set_notices(settings, now)
    }

    pub fn set_notices(&mut self, settings: Settings, now: Now) -> Vec<Do> {
        let out = self.drive(now, |notices, accounts| {
            notices.set(accounts, settings, now)
        });
        self.after(out, now)
    }

    /// Takes the sounds that someone chose in 1.x, from the text of its `choices.json`. Call it
    /// at every start after [`Client::use_notices`], until [`Client::has_sounds_of_1x`]. It
    /// counts once, and never replaces something that was chosen here.
    pub fn sounds_from_1x(&mut self, text: &str, now: Now) -> Vec<Do> {
        let Ok(choices) = serde_json::from_str::<Value>(text) else {
            return vec![];
        };
        if choices["format"] != "aulora-choices-handoff" || choices["version"] != 1 {
            return vec![];
        }
        let Some(alerts) = self.alerts.as_mut().filter(|own| !own.has_sounds_of_1x) else {
            return vec![];
        };
        // Also if there was nothing to take, so that nobody looks again.
        alerts.has_sounds_of_1x = true;
        let mut settings = alerts.notices.settings().clone();
        if settings.sounds == Sounds::default() {
            settings.sounds = Sounds::of_1x(&choices["sounds"]).unwrap_or_default();
        }
        self.set_notices(settings, now)
    }

    /// Whether [`Client::sounds_from_1x`] is done, and what came of it is on the disk. The app
    /// can end right after a choice, so only what was there at the start counts: this is true
    /// from the next start on.
    pub fn has_sounds_of_1x(&self) -> bool {
        let alerts = self.alerts.as_ref();
        alerts.is_some_and(|own| own.had_sounds_of_1x)
    }

    /// What is chosen on the server of this account.
    pub fn notice_choices(&self, account: u64) -> Option<&Choices> {
        self.alerts.as_ref()?.notices.choices(account)
    }

    /// Changes that. If the server refuses it, the reason is said on whatever is open.
    pub fn choose_notices(&mut self, account: u64, edit: &Edit, now: Now) -> Vec<Do> {
        let out = self.drive(now, |notices, accounts| {
            notices.choose(accounts, account, edit, now)
        });
        self.after(out, now)
    }

    /// A call rings while nobody looks at the app, and no notice was asked for. Says how things
    /// stand, for the system's log, and names nobody.
    pub fn unannounced_ring(&self) -> Option<String> {
        let alerts = self.alerts.as_ref().filter(|_| !self.is_shown)?;
        let all = self.calling.calls.as_ref()?;
        let is_known = |call: &Id| alerts.rings.iter().any(|rang| rang.call == *call);
        let mut all = all.ringing(&self.accounts, self.now).into_iter();
        let (number, call) = all.find(|(_, call)| !is_known(&call.id))?;
        let notices = &alerts.notices;
        Some(notices.ring_state(&self.accounts, number, &call.id, self.now))
    }

    /// Until when this phone is quiet, in Unix milliseconds.
    pub fn quiet_until(&self) -> Option<i64> {
        self.alerts.as_ref()?.notices.quiet_until(self.now)
    }

    /// Whether the system lets the app show notices. [`Action::AllowNotices`] leads to it.
    pub fn notices_allowed(&self) -> Allowed {
        let alerts = self.alerts.as_ref();
        alerts.map_or(Allowed::Unknown, |own| own.reach.allowed)
    }

    /// For you, in one account.
    pub(crate) fn inbox(&self, account: u64) -> Option<Inbox> {
        let alerts = self.alerts.as_ref()?;
        alerts.notices.inbox(&self.accounts, account, self.now)
    }

    /// What the buttons about notices do.
    pub(crate) fn about_notices(&mut self, action: &Action, now: Now) -> Vec<Do> {
        let Some(alerts) = &mut self.alerts else {
            return vec![];
        };
        match action {
            Action::AllowNotices => alerts.out.push(match alerts.reach.allowed {
                // The system asks only once. After that, only its settings help.
                Allowed::No => Alert::OpenSettings,
                _ => Alert::AskPermission,
            }),
            Action::OpenNoticeSettings => alerts.out.push(Alert::OpenSettings),
            Action::NoNotices => alerts.later = true,
            Action::WakeBy(app) => alerts.reach.unified.choose(app.clone()),
            Action::TryNotice(cue) => alerts.out.push(Alert::Show(Box::new(trial(*cue)))),
            Action::OpenForYou(number) => {
                self.notice = None;
                self.panes.push(*number, Pane::ForYou);
            }
            Action::GoTo(number, place, entry) => {
                let mut out = self.go_to(*number, place, now);
                // The chat marks its own as soon as they are read.
                let own = ["message:", "channel:", "thread:"];
                if !own.iter().any(|start| entry.starts_with(start)) {
                    out.extend(self.drive(now, |notices, accounts| {
                        notices.see(accounts, *number, entry, now)
                    }));
                }
                return out;
            }
            Action::OlderThreads(number) => {
                return self.drive(now, |notices, accounts| {
                    notices.older(accounts, *number, now)
                });
            }
            Action::SeeAll(number) => {
                return self.drive(now, |notices, accounts| {
                    notices.see_all(accounts, *number, now)
                });
            }
            _ => {}
        }
        vec![]
    }

    /// Asks in the list of channels, and never by surprise: only if someone's server can wake
    /// this phone, and only until they have answered.
    /// The same if several apps could do that, and somebody has to choose one.
    pub(crate) fn offer(&self, account: u64) -> Option<[(&'static str, Row); 2]> {
        let alerts = self.alerts.as_ref()?;
        let reach = &alerts.reach;
        if alerts.later || !alerts.notices.settings().on {
            return None;
        }
        let asks = reach.allowed == Allowed::NotAsked && reach.is_possible();
        let row = |title: &str, detail: &str, action| Row {
            title: title.into(),
            detail: detail.into(),
            tap: Some((action, "Choose")),
            ..Row::default()
        };
        let not_now = ("notices no", row("Not now", "", Action::NoNotices));
        if reach.allowed == Allowed::Yes && reach.is_open() {
            let waking = reach.waking(account)?;
            let choose = Action::Pick(account, Box::new(waking.pick()));
            let choose = row("Choose what wakes Aulora", &waking.detail(), choose);
            return Some([("notices by", choose), not_now]);
        }
        let allow = "Hear of it when someone writes to you while Aulora is closed.";
        asks.then(|| {
            [
                (
                    "notices yes",
                    row("Turn on notifications", allow, Action::AllowNotices),
                ),
                not_now,
            ]
        })
    }

    // Behind it.

    fn after(&mut self, mut out: Vec<Do>, now: Now) -> Vec<Do> {
        self.settled(&mut out, now);
        out
    }

    /// Lets the notices decide something, and passes on what comes of it.
    fn drive(
        &mut self,
        now: Now,
        decide: impl FnOnce(&mut Notices, &mut Accounts) -> Step,
    ) -> Vec<Do> {
        let Some(alerts) = &mut self.alerts else {
            return vec![];
        };
        alerts.looks = true;
        let step = decide(&mut alerts.notices, &mut self.accounts);
        for id in step.hides {
            alerts.hide(id);
        }
        for begins in step.leaves {
            alerts.out.push(Alert::HideAll(begins));
        }
        for number in step.taken {
            if let Some(owner) = self.rooms.owner(number).map(str::to_owned) {
                alerts.out.push(Alert::TookIn { owner });
            }
        }
        for notice in step.shows {
            if let (Kind::Ring, Place::Call { call, .. }) = (notice.kind, &notice.place) {
                alerts.rings.retain(|rang| rang.notice.id != notice.id);
                alerts.rings.push(Rang {
                    call: call.clone(),
                    notice: notice.clone(),
                    is_silent: false,
                });
            }
            alerts.out.push(Alert::Show(Box::new(notice)));
        }
        let mut arrived = None;
        for (wake, outcome) in step.woken {
            match outcome {
                Outcome::Shown(notice) if wake.is_some() && alerts.going == wake => {
                    alerts.going = None;
                    alerts.asked.retain(|asked| asked.wake != wake);
                    arrived = Some(notice.id);
                }
                outcome => {
                    // Without one, somebody touched it, and is there already.
                    let asked = alerts.asked.iter_mut().find(|asked| asked.wake == wake);
                    if let Some(outcome) = asked.and_then(|asked| asked.hear(outcome)) {
                        alerts.asked.retain(|asked| asked.wake != wake);
                        alerts.out.push(Alert::Done(wake, outcome));
                    }
                }
            }
        }
        alerts.wake = step.wake.map(|after| now.ticks + after);
        for job in step.jobs {
            let account = job.account;
            if self.is_iphone
                && let Some(text) = job.ledger()
                && let Some(owner) = self.rooms.owner(account)
            {
                let owner = owner.to_owned();
                alerts.out.push(Alert::Ledger { owner, text });
            }
            self.rooms.errands.push(Errand::Remember { account, job });
        }
        let mut out = step.dos;
        for words in step.says {
            self.tell(&words);
        }
        if let Some(id) = arrived {
            // They touched the text that stood for it, so it needn't show up as well.
            out.extend(self.arrive(&id, None, now).1);
        }
        out
    }

    /// Passes on what an account was told.
    pub(crate) fn notices_told(&mut self, told: &Told, now: Now) -> Vec<Do> {
        let named = |accounts: &Accounts, number: u64| accounts.account(number).map(lasting);
        if let Some(alerts) = &mut self.alerts {
            match told {
                Told::Answer {
                    number,
                    ticket,
                    answer,
                } => {
                    if let Some(name) = named(&self.accounts, *number) {
                        alerts.reach.answered(&name, *number, *ticket, answer, now);
                    }
                }
                Told::News { number, news } => {
                    if let Some(name) = named(&self.accounts, *number) {
                        alerts.reach.hear(&name, *number, news);
                    }
                    if let News::Done { op, .. } | News::Failed { op, .. } = news {
                        for (_, until) in alerts.lingers.iter_mut().filter(|(own, _)| own == op) {
                            *until = now.ticks;
                        }
                    }
                }
                _ => {}
            }
        }
        self.drive(now, |notices, accounts| {
            notices.told(accounts, std::slice::from_ref(told), now)
        })
    }

    /// Whatever is left to do once everything else has settled. Nothing comes back when there is
    /// nothing more.
    pub(crate) fn look_at_notices(&mut self, now: Now) -> Vec<Do> {
        if self.alerts.is_none() || !self.accounts.is_ready() {
            return vec![];
        }
        let mut out = vec![];
        let front = self.in_front();
        let lists = self.open_lists();
        let Some(alerts) = &mut self.alerts else {
            return out;
        };
        let pushes = mem::take(&mut alerts.pushes);
        let touched = mem::take(&mut alerts.touched);
        let behind = alerts.notices.is_behind(&self.accounts);
        let moved = alerts.front != front;
        alerts.front.clone_from(&front);
        let old = mem::replace(&mut alerts.lists, lists.clone());
        if behind {
            out.extend(self.drive(now, |notices, accounts| notices.told(accounts, &[], now)));
        }
        if moved {
            out.extend(self.drive(now, |notices, accounts| notices.front(accounts, front, now)));
        }
        let changed = |one: &&u64| old.contains(one) != lists.contains(one);
        for number in old.iter().chain(&lists).filter(changed) {
            let open = lists.contains(number);
            out.extend(self.drive(now, |notices, accounts| {
                notices.list(accounts, *number, open, now)
            }));
        }
        for (server, wake, is_silent) in pushes {
            out.extend(self.push_came(&server, wake, is_silent, now));
        }
        for touch in touched {
            out.extend(self.touch(touch, now));
        }
        if let Some(alerts) = &mut self.alerts
            && mem::take(&mut alerts.sweeps)
        {
            alerts.try_again();
            let begins = Notices::begins(&self.accounts);
            alerts.out.push(Alert::HideOthers(begins));
            if alerts.is_iphone {
                alerts.out.push(Alert::Look);
            }
        }
        self.remind_ahead(now);
        if let Some(alerts) = &mut self.alerts {
            alerts.list(now);
        }
        out.extend(self.keep_in_reach(now));
        out.extend(self.enter_answered(now));
        out.extend(self.stop_lingering(now));
        self.share_rings();
        out
    }

    /// A call rings once: in the app if that can, and otherwise in its notice. It never rings
    /// into another call. Someone can leave the app, come back or end the other call while it
    /// rings, and then the notice is shown again, with its sound or without.
    fn share_rings(&mut self) {
        let rings = self.alerts.iter().flat_map(|alerts| &alerts.rings);
        let silent: Vec<_> = rings.map(|rang| self.silences_ring(&rang.call)).collect();
        let is_iphone = self.is_iphone;
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        for (rang, silent) in alerts.rings.iter_mut().zip(silent) {
            // One that nobody knows any more is over in a moment, and must not begin again.
            let Some(silent) = silent else { continue };
            if rang.notice.cue.is_none() || rang.is_silent == silent {
                continue;
            }
            rang.is_silent = silent;
            let mut notice = rang.notice.clone();
            notice.cue = notice.cue.filter(|_| !silent);
            let waiting = alerts.out.iter_mut().find_map(|alert| match alert {
                Alert::Show(waiting) if waiting.id == notice.id => Some(waiting),
                _ => None,
            });
            // The system may not have it yet.
            if let Some(waiting) = waiting {
                **waiting = notice;
                continue;
            }
            if silent && !is_iphone {
                // Android repeats the ringtone, and may go on with it when only another notice
                // takes its place. The ring itself isn't forgotten.
                alerts.out.push(Alert::Hide(notice.id.clone()));
            }
            alerts.out.push(Alert::Show(Box::new(notice)));
        }
    }

    /// Joins the call that someone answered, once this phone knows that it rings for them.
    fn enter_answered(&mut self, now: Now) -> Vec<Do> {
        let Some(alerts) = &mut self.alerts else {
            return vec![];
        };
        // Too late, or nobody is signed in there any more.
        alerts.joins.take_if(|(.., until)| *until <= now.ticks);
        let Some((number, call, _)) = alerts.joins.clone() else {
            return vec![];
        };
        let account = self.accounts.account(number);
        if !account.is_some_and(Account::is_online) || !self.rings_for(number, &call) {
            return vec![];
        }
        if let Some(alerts) = &mut self.alerts {
            alerts.joins = None;
        }
        self.do_in_call(number, &Act::Answer(call));
        vec![]
    }

    /// They go into a call by themselves. An answer from before would take them out of it again.
    pub(crate) fn forget_answer(&mut self) {
        if let Some(alerts) = &mut self.alerts {
            alerts.joins = None;
        }
    }

    /// They don't want to answer this one any more.
    pub(crate) fn forget_answer_to(&mut self, account: u64, call: &Id) {
        if let Some(alerts) = &mut self.alerts {
            let is_it = |own: &mut (u64, Id, u64)| own.0 == account && own.1 == *call;
            alerts.joins.take_if(is_it);
        }
    }

    /// Ends the connection that was only for declining calls.
    fn stop_lingering(&mut self, now: Now) -> Vec<Do> {
        let over = |alerts: &mut Alerts| {
            let before = alerts.lingers.len();
            alerts.lingers.retain(|(_, until)| *until > now.ticks);
            before > 0 && alerts.lingers.is_empty()
        };
        // Not while another one is still on its way.
        let ended = self.alerts.as_mut().is_some_and(over);
        if ended && !self.is_shown {
            self.accounts.shown(false, now)
        } else {
            vec![]
        }
    }

    /// Says that someone doesn't want to answer this call.
    fn decline(&mut self, id: &str, place: Option<Place>, now: Now) -> Vec<Do> {
        let number = self.alerts.as_ref().and_then(|own| own.notices.whose(id));
        let (Some(number), Some(Place::Call { call, .. })) = (number, place) else {
            return vec![];
        };
        self.forget_answer_to(number, &call);
        let mut out = self.drive(now, |notices, accounts| {
            notices.declined(accounts, number, &call, now)
        });
        if !self.is_shown {
            out.extend(self.accounts.shown(true, now));
        }
        let command = DeclineCall { call };
        if let Some((op, dos)) = self.accounts.change(number, &command, now) {
            out.extend(dos);
            if let Some(alerts) = self.alerts.as_mut().filter(|_| !self.is_shown) {
                alerts.lingers.push((op, now.ticks + PATIENCE));
            }
        }
        if let Some(alerts) = &mut self.alerts {
            alerts.hide(id.to_owned());
        }
        out
    }

    fn keep_in_reach(&mut self, now: Now) -> Vec<Do> {
        let Some(alerts) = &mut self.alerts else {
            return vec![];
        };
        let on = alerts.notices.settings().on;
        let platform = if self.is_iphone { "ios" } else { "android" };
        let out = alerts
            .reach
            .look(&mut self.accounts, on, platform, now, &mut alerts.out);
        // Right after a start nothing is known yet, and that isn't zero.
        let is_empty = self.accounts.signed_in().next().is_none();
        if is_empty || self.accounts.signed_in().any(Account::is_online) {
            let badge = alerts.notices.badge(&self.accounts, now);
            if alerts.badge.replace(badge) != Some(badge) {
                alerts.out.push(Alert::Badge(badge));
            }
        }
        let memory = Memory {
            settings: alerts.notices.settings().clone(),
            later: alerts.later,
            known: alerts.reach.known.clone(),
            unified: alerts.reach.unified.kept.clone(),
            has_sounds_of_1x: alerts.has_sounds_of_1x,
        };
        let again = alerts.unkept.is_some_and(|at| at <= now.ticks);
        if again || memory != alerts.kept {
            if again {
                alerts.unkept = Some(now.ticks + WRITE_AGAIN);
            }
            if let Ok(text) = serde_json::to_string(&memory) {
                alerts.out.push(Alert::Keep(text));
            }
            alerts.kept = memory;
        }
        out
    }

    pub(crate) fn notices_wake(&self) -> Option<u64> {
        let alerts = self.alerts.as_ref()?;
        let wakes = [
            alerts.wake,
            alerts.unkept,
            alerts.unlisted,
            alerts.reach.wake(),
            alerts.lingers.iter().map(|(_, until)| *until).min(),
            alerts.joins.as_ref().map(|(.., until)| *until),
        ];
        wakes.into_iter().flatten().min()
    }

    /// The account that answers a call, and which one.
    #[cfg(test)]
    pub(crate) fn joining(&self) -> Option<(u64, &Id)> {
        let joins = self.alerts.as_ref()?.joins.as_ref();
        joins.map(|(account, call, _)| (*account, call))
    }

    /// When it is tried again to tell a server where this phone is.
    #[cfg(test)]
    pub(crate) fn reach_wake(&self) -> Option<u64> {
        self.alerts.as_ref()?.reach.wake()
    }

    /// Something was to happen by now.
    pub(crate) fn notices_due(&mut self, now: Now) -> Vec<Do> {
        let due = |alerts: &Alerts| alerts.wake.is_some_and(|at| at <= now.ticks);
        if self.alerts.as_ref().is_some_and(due) {
            self.drive(now, |notices, accounts| notices.tick(accounts, now))
        } else {
            vec![]
        }
    }

    /// The book of an account came from its store.
    pub(crate) fn remembered(&mut self, back: aulora_client_notices::Back, now: Now) -> Vec<Do> {
        self.drive(now, |notices, accounts| notices.back(accounts, back, now))
    }

    /// What someone sees now. No notice comes for that.
    fn in_front(&self) -> Vec<Front> {
        let covered =
            self.accounts.enter().is_some() || self.is_sharing() || self.arriving.is_covering();
        let Some(account) = self.panes.here().copied().filter(|_| !covered) else {
            return vec![];
        };
        let place = match self.panes.top() {
            Some(Pane::ForYou) => Place::ForYou,
            Some(Pane::Room(room)) => place_of(room),
            Some(Pane::Services(services::Pane::Meeting(meeting))) => Place::Meeting {
                meeting: meeting.clone(),
            },
            Some(Pane::Board(board::Pane::Card(card))) => Place::Card {
                board: None,
                card: card.clone(),
            },
            _ => return vec![],
        };
        if self.is_shown {
            vec![Front { account, place }]
        } else {
            vec![]
        }
    }

    fn open_lists(&self) -> Vec<u64> {
        let all = self.accounts.all().iter().map(|own| own.number);
        let open = |number: &u64| self.panes.open(number).contains(&Pane::ForYou);
        all.filter(open).collect()
    }

    fn touch(&mut self, touch: Touch, now: Now) -> Vec<Do> {
        let Some(alerts) = &mut self.alerts else {
            return vec![];
        };
        if !self.accounts.is_ready() {
            alerts.touched.push(touch);
            return vec![];
        }
        let out = match touch {
            Touch::Notice(id, place) => self.arrive(&id, place, now).1,
            Touch::Answer(id, place, until) => {
                let call = match &place {
                    Some(Place::Call { call, .. }) => Some(call.clone()),
                    _ => None,
                };
                let (account, out) = self.arrive(&id, place, now);
                if let (Some(account), Some(call)) = (account, call)
                    && let Some(alerts) = &mut self.alerts
                {
                    alerts.joins = Some((account, call, until));
                }
                out
            }
            Touch::Decline(id, place) => self.decline(&id, place, now),
            Touch::Push(server, wake) => {
                let numbers = alerts.reach.whose(&self.accounts, &server);
                // Until the server has said what it is about.
                if let [only] = numbers[..] {
                    self.arriving.uncover();
                    self.panes.go(Some(only));
                }
                alerts.going.clone_from(&wake);
                self.woken(&server, wake, now)
            }
        };
        self.after(out, now)
    }

    /// Goes to where a notice leads. Right after a start the store may not have said that yet,
    /// so `place` came with the notice. Also returns the account, if it is still signed in.
    fn arrive(&mut self, id: &str, place: Option<Place>, now: Now) -> (Option<u64>, Vec<Do>) {
        let mut found = None;
        let mut out = self.drive(now, |notices, accounts| {
            let (known, step) = notices.touched(accounts, id, now);
            // Only ever in an account that is still signed in.
            found = known.or_else(|| Some((notices.whose(id)?, place?)));
            step
        });
        if let Some(alerts) = &mut self.alerts {
            alerts.hide(id.to_owned());
        }
        let account = found.as_ref().map(|(account, _)| *account);
        if let Some((account, place)) = found {
            out.extend(self.go_to(account, &place, now));
        }
        (account, out)
    }

    /// Whether boards can be opened there. Right after a start nobody knows, and then the board
    /// itself says it.
    fn has_boards(&self, account: u64) -> bool {
        let account = self.accounts.account(account);
        account.is_some_and(|own| own.lists.me().is_none() || is_there(own, Section::Board))
    }

    /// Opens a place. What has no screen on a phone yet is at least in For you.
    fn go_to(&mut self, account: u64, place: &Place, now: Now) -> Vec<Do> {
        self.notice = None;
        self.sharing = None;
        self.arriving.uncover();
        if self.accounts.enter().is_some() {
            // Someone was adding a workspace, which would cover it.
            self.owed.extend(self.accounts.cancel());
        }
        let room = |channel: &Id, thread: Option<&Id>| Room {
            account,
            channel: channel.clone(),
            thread: thread.cloned(),
        };
        match place {
            Place::Channel {
                channel,
                message: Some(message),
            } => return self.open_message(room(channel, None), message.clone(), now),
            Place::Channel { channel, .. }
            | Place::Call {
                channel: Some(channel),
                ..
            } => {
                let room = room(channel, None);
                self.panes.push(account, Pane::Room(room));
            }
            Place::Thread {
                channel,
                thread,
                message,
            } => {
                let room = room(channel, Some(thread));
                self.panes.push(account, Pane::Room(room.clone()));
                if let Some(message) = message {
                    // Newer replies can fill all that is loaded of it.
                    let mut out = self.sync(now);
                    let (root, message) = (thread.clone(), message.clone());
                    out.extend(
                        self.with(&room, now, |talk, now| talk.go_to_reply(root, message, now)),
                    );
                    return out;
                }
            }
            Place::Meeting { meeting } => {
                let pane = services::Pane::Meeting(meeting.clone());
                self.panes.push(account, Pane::Services(pane));
            }
            Place::Card { board, card } if self.has_boards(account) => {
                // The way back leads to its board.
                let board = board.clone().map(board::Pane::Board);
                for pane in board.into_iter().chain([board::Pane::Card(card.clone())]) {
                    self.panes.push(account, Pane::Board(pane));
                }
            }
            Place::Review { repository, number } => {
                self.open_review(account, repository, *number);
            }
            Place::Own { route } => {
                let pane = services::leads_to(route).map(Pane::Services);
                self.panes.push(account, pane.unwrap_or(Pane::ForYou));
            }
            Place::Connections => {
                self.panes
                    .push(account, Pane::Services(services::Pane::Connections));
            }
            Place::File { file } => {
                let pane = drive::Pane::File(file.clone());
                self.panes.push(account, Pane::Drive(pane));
            }
            _ => {
                self.panes.push(account, Pane::ForYou);
            }
        }
        vec![]
    }
}

/// Whether the system shows this notice for an account that isn't on this phone any more, with
/// what [`Client::begins`] says. The other notices of the app name no account.
pub fn is_left_over(id: &str, begins: &[String]) -> bool {
    id.contains('/') && !begins.iter().any(|own| id.starts_with(own))
}

/// What someone sees and hears who tries it out. It belongs to no account, so a touch on it
/// only opens the app.
fn trial(cue: Cue) -> Notice {
    let (kind, title) = match cue {
        Cue::Message => (Kind::Message, "A message"),
        Cue::Mention => (Kind::Mention, "Someone mentions you"),
        Cue::Ring => (Kind::Ring, "A call"),
    };
    Notice {
        id: TRIAL.into(),
        account: 0,
        kind,
        place: Place::ForYou,
        title: title.into(),
        body: "This is what it looks and sounds like.".into(),
        when: None,
        group: TRIAL.into(),
        cue: Some(cue),
        until: None,
    }
}

fn place_of(room: &Room) -> Place {
    let channel = room.channel.clone();
    match room.thread.clone() {
        Some(thread) => Place::Thread {
            channel,
            thread,
            message: None,
        },
        None => Place::Channel {
            channel,
            message: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(left: usize) -> Asked {
        Asked {
            wake: Id::new("w1"),
            left,
            outcome: Outcome::Nothing,
        }
    }

    #[test]
    fn a_push_is_done_once_every_account_has_looked() {
        let shown = || Outcome::Shown(Box::new(trial(Cue::Message)));
        assert_eq!(asked(1).hear(Outcome::Nothing), Some(Outcome::Nothing));
        // The first one has nothing, and that says nothing about the second.
        let mut two = asked(2);
        assert_eq!(two.hear(Outcome::Nothing), None);
        assert_eq!(two.hear(shown()), Some(shown()));
        // Nor does a notice.
        let mut two = asked(2);
        assert_eq!(two.hear(shown()), None);
        assert_eq!(two.hear(Outcome::Unreachable), Some(shown()));
        // One that nobody could reach may have something.
        let mut two = asked(2);
        assert_eq!(two.hear(Outcome::Unreachable), None);
        assert_eq!(two.hear(Outcome::Nothing), Some(Outcome::Unreachable));
    }
}
