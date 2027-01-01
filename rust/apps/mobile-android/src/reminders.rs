//! Reminders of someone's own events. `aulora-screens` gives them beforehand, and Android shows
//! nothing by itself at a moment: an alarm wakes [`NoticeReceiver`], which does, without the rest
//! of the app.
//!
//! **The [`ReminderFile`] of `aulora-screens` alone says what may be shown.** It is written before an
//! alarm is set, and before one is cancelled. An alarm asks it when its moment comes, and so does the
//! phone when it starts again. What isn't in there is never shown, whoever still has it.
//!
//! Android forgets its alarms when the phone is turned off. So the words are in a file too, and the
//! alarms are set again after a restart. What an event is called is private, and that file is sealed
//! with a key that never leaves Android's key store.

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
};

use aulora_client_notices::{Cue, Kind, Notice, Place};
use aulora_screens::alerts::{ReminderFile, Reminders as List, mark};
use jni::{Env, errors::Result, refs::Reference as _, sys::jint};
use serde::{Deserialize, Serialize};

use crate::{
    android::*,
    app,
    net::{Sealing, open, replace, seal, split},
    notices::{self, FLAGS, OPEN},
};

const ALARM_SERVICE: &str = "alarm";
/// Comes after [`OPEN`] in the action of an alarm. Android tells two intents apart by that, and
/// not by what comes along.
const LATER: &str = "later ";
/// The whole reminder, as JSON.
const EXTRA: &str = "reminder";
const STARTED: &str = "android.intent.action.BOOT_COMPLETED";
const FILE: &str = "reminders";
/// What the key is called in Android's key store.
const KEY: &str = "aulora.reminders.v1";
const OWN: Sealing<'static> = Sealing {
    key: KEY,
    purpose: b"aulora reminders v1",
};

// Values of public constants in the Android SDK.
/// Wakes the phone, by the clock that it shows.
const RTC_WAKEUP: jint = 0;
/// Android 12 and later take no shorter one.
const WINDOW: i64 = 10 * 60_000;

/// What there is to show, and when. All moments are in Unix milliseconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Reminder {
    at: i64,
    /// After that it says nothing new.
    until: Option<i64>,
    id: String,
    place: Place,
    title: String,
    body: String,
    group: String,
    /// It may be heard.
    cue: bool,
    /// What the list says about these words.
    mark: u32,
}

impl Reminder {
    fn of(at: i64, notice: &Notice) -> Self {
        Self {
            at,
            until: notice.until,
            id: notice.id.clone(),
            place: notice.place.clone(),
            title: notice.title.clone(),
            body: notice.body.clone(),
            group: notice.group.clone(),
            cue: notice.cue.is_some(),
            mark: mark(notice),
        }
    }

    /// Whether it may still be shown: not after the event has begun, nor if somebody has changed
    /// it, signed out or switched it off since.
    fn is_wanted(&self, list: &List, now: i64) -> bool {
        !self.is_over(now) && list.allows(&self.id, self.at, self.mark)
    }

    fn is_over(&self, now: i64) -> bool {
        self.until.unwrap_or(self.at) <= now
    }

    fn notice(self) -> Notice {
        Notice {
            id: self.id,
            // It only matters while the app runs, and the ID says it too.
            account: 0,
            kind: Kind::Own,
            place: self.place,
            title: self.title,
            body: self.body,
            when: None,
            group: self.group,
            cue: self.cue.then_some(Cue::Mention),
            // Once it is there, it stays until someone has seen it.
            until: None,
        }
    }
}

/// The words of those that Android has, for the next start of the phone.
#[derive(Default)]
pub struct Reminders {
    folder: Option<PathBuf>,
    /// Nothing until one changes: what an earlier run has left stays until then.
    all: RefCell<Option<Vec<Reminder>>>,
}

impl Reminders {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            all: RefCell::default(),
        }
    }

    fn read(&self, env: &mut Env) -> Vec<Reminder> {
        let file = self.folder.as_ref().map(|folder| folder.join(FILE));
        let sealed = file.and_then(|file| fs::read(file).ok());
        let Some((nonce, sealed)) = sealed.as_deref().and_then(split) else {
            return vec![];
        };
        let opened = open(env, OWN, nonce, sealed);
        if opened.is_err() {
            env.exception_clear();
        }
        let opened = opened.ok().flatten();
        opened
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    /// Takes one away, and puts this in its place.
    fn change(&self, env: &mut Env, id: &str, new: Option<Reminder>) {
        let mut all = self.all.borrow_mut();
        let all = all.get_or_insert_with(|| self.read(env));
        all.retain(|one| one.id != id);
        all.extend(new);
    }

    /// The app may have ended after the list had changed and before this file did. So the words of
    /// somebody who left can still be in it.
    pub fn sweep(&self, env: &mut Env) {
        let Some(folder) = &self.folder else { return };
        if self.all.borrow().is_some() || !folder.join(FILE).exists() {
            return;
        }
        let (all, list) = (self.read(env), ReminderFile::new(folder).read());
        let now = app::unix();
        if !all.iter().all(|one| one.is_wanted(&list, now)) {
            self.all.replace(Some(all));
        }
    }

    /// Writes them down after everything that a call has changed. If the phone can't, the file
    /// goes: better none after a restart than those of somebody who left. Returns whether the phone
    /// has everything that it needs for a restart.
    pub fn keep(&self, env: &mut Env) -> bool {
        let Some(folder) = &self.folder else {
            return false;
        };
        let Some(all) = self.all.take() else {
            return true;
        };
        let (list, now) = (ReminderFile::new(folder).read(), app::unix());
        let all = all.into_iter().filter(|one| one.is_wanted(&list, now));
        let all: Vec<_> = all.collect();
        if !all.is_empty() && write(env, folder, &all) {
            return true;
        }
        let _ = fs::remove_file(folder.join(FILE));
        all.is_empty()
    }

    /// Android has shown this one, so it doesn't come once more after a restart of the phone. One
    /// whose moment came while the phone was off is still in the file, and comes then.
    fn shown(&self, env: &mut Env, one: &Reminder) {
        let Some(folder) = &self.folder else { return };
        let Some(left) = without(self.read(env), one) else {
            return;
        };
        if left.is_empty() {
            let _ = fs::remove_file(folder.join(FILE));
        } else {
            // If that fails, the others matter more than seeing this one twice.
            write(env, folder, &left);
        }
    }
}

/// The words of these in place of what is in the file. False if that stayed as it was.
fn write(env: &mut Env, folder: &Path, all: &[Reminder]) -> bool {
    let Ok(text) = serde_json::to_vec(all) else {
        return false;
    };
    match seal(env, OWN, &text) {
        Ok(sealed) => replace(&folder.join(FILE), &sealed).is_ok(),
        Err(_) => {
            env.exception_clear();
            false
        }
    }
}

/// All but this very one. Nothing if it isn't among them: another one for the same event is still to
/// come.
fn without(mut all: Vec<Reminder>, one: &Reminder) -> Option<Vec<Reminder>> {
    let is_it = |own: &Reminder| (&own.id, own.at, own.mark) == (&one.id, one.at, one.mark);
    let at = all.iter().position(is_it)?;
    all.remove(at);
    Some(all)
}

fn alarms<'local>(env: &mut Env<'local>, context: &Context) -> Result<AlarmManager<'local>> {
    let name = env.new_string(ALARM_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    env.cast_local::<AlarmManager>(service)
}

/// What an alarm sends to [`hear`]. One for the same notice replaces the one before.
fn sends<'local>(
    env: &mut Env<'local>,
    context: &Context,
    id: &str,
    extras: &[(&str, &str)],
) -> Result<PendingIntent<'local>> {
    let name = format!("{LATER}{id}");
    let intent = notices::leads::<NoticeReceiver>(env, context, &name, extras)?;
    PendingIntent::get_broadcast(env, context, 0, &intent, FLAGS)
}

fn set(env: &mut Env, context: &Context, one: &Reminder) -> Result<()> {
    let text = serde_json::to_string(one).unwrap_or_default();
    let then = sends(env, context, &one.id, &[(EXTRA, &text)])?;
    let alarms = alarms(env, context)?;
    if since(31) {
        // An exact one needs a permission now, which new installs don't have. Rather too early
        // than too late: the words say when the event is.
        alarms.set_window(env, RTC_WAKEUP, one.at - WINDOW, WINDOW, &then)
    } else {
        alarms.set_exact_and_allow_while_idle(env, RTC_WAKEUP, one.at, &then)
    }
}

/// Shows this at that moment.
pub fn give(
    env: &mut Env,
    context: &Context,
    kept: &Reminders,
    at: i64,
    notice: &Notice,
) -> Result<()> {
    let one = Reminder::of(at, notice);
    set(env, context, &one)?;
    kept.change(env, &notice.id, Some(one));
    Ok(())
}

/// Doesn't show it any more.
pub fn take_back(env: &mut Env, context: &Context, kept: &Reminders, id: &str) -> Result<()> {
    // The list doesn't have it any more, so Android can't bring it back, whatever it says now.
    kept.change(env, id, None);
    let then = sends(env, context, id, &[])?;
    alarms(env, context)?.cancel(env, &then)?;
    notices::hide(env, context, id)
}

/// What [`NoticeReceiver`] gets, if it is about reminders. False if it is about something else.
/// Only this app and Android itself can send it anything.
pub fn hear(
    env: &mut Env,
    context: &Context,
    intent: &Intent,
    folder: impl FnOnce(&mut Env) -> Option<PathBuf>,
) -> Result<bool> {
    let action = intent.get_action(env)?;
    if action.is_null() {
        return Ok(false);
    }
    let action = action.try_to_string(env)?;
    let is_start = action == STARTED;
    if !is_start && !action.starts_with(&format!("{OPEN}{LATER}")) {
        return Ok(false);
    }
    // Without a folder there is no list, and then nothing may be shown.
    let Some(folder) = folder(env) else {
        return Ok(true);
    };
    let list = ReminderFile::new(&folder).read();
    if is_start {
        for one in Reminders::new(Some(folder)).read(env) {
            // The phone can have been off at its moment. Then Android shows it now.
            if one.is_wanted(&list, app::unix()) && set(env, context, &one).is_err() {
                env.exception_clear();
            }
        }
        return Ok(true);
    }
    let text = notices::extra(env, intent, EXTRA)?;
    let one = text.and_then(|text| serde_json::from_str::<Reminder>(&text).ok());
    // A phone that nobody touched can be very late.
    if let Some(one) = one.filter(|one| one.is_wanted(&list, app::unix())) {
        notices::show(env, context, &one.clone().notice())?;
        Reminders::new(Some(folder)).shown(env, &one);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice() -> Notice {
        Notice {
            id: "own:calendar/event/2027-01-15~1f".into(),
            account: 3,
            kind: Kind::Own,
            place: Place::Own {
                route: "calendar/event/2027-01-15~1f".into(),
            },
            title: "Standup".into(),
            body: "Today, 09:00 to 09:30".into(),
            when: None,
            group: "calendar".into(),
            cue: Some(Cue::Mention),
            until: Some(2_000),
        }
    }

    #[test]
    fn a_reminder_comes_back_as_it_was() {
        let one = Reminder::of(1_000, &notice());
        let text = serde_json::to_string(&one).unwrap();
        let read: Reminder = serde_json::from_str(&text).unwrap();
        assert_eq!(read, one);
        let wanted = Notice {
            account: 0,
            until: None,
            ..notice()
        };
        assert_eq!(read.notice(), wanted);
    }

    /// An alarm, or the file after a restart, can have what somebody has taken back or changed.
    #[test]
    fn only_what_is_in_the_list_is_shown() {
        let one = Reminder::of(1_000, &notice());
        let list = |at: i64, mark: u32| -> List {
            let own = serde_json::json!({
                "owner": "mira", "at": at, "shows": "full", "cue": "mention", "mark": mark,
            });
            serde_json::from_value(serde_json::json!({ (one.id.as_str()): own })).unwrap()
        };
        assert!(one.is_wanted(&list(1_000, one.mark), 500));
        // Too late, or at another moment, or with other words, or not at all.
        assert!(!one.is_wanted(&list(1_000, one.mark), 2_000));
        assert!(!one.is_wanted(&list(1_500, one.mark), 500));
        let mut other = notice();
        other.title = "Retro".into();
        assert!(!one.is_wanted(&list(1_000, mark(&other)), 500));
        assert!(!one.is_wanted(&List::default(), 500));
    }

    /// Somebody can restart the phone before the event, after they have seen the reminder or while
    /// its moment passes.
    #[test]
    fn only_a_reminder_that_was_not_shown_comes_after_a_restart_of_the_phone() {
        let one = Reminder::of(1_000, &notice());
        let other = Reminder {
            id: "own:calendar/event/2027-01-15~2f".into(),
            ..one.clone()
        };
        let list: serde_json::Map<String, serde_json::Value> = [&one, &other]
            .into_iter()
            .map(|one| {
                let own = serde_json::json!({
                    "owner": "mira", "at": one.at, "shows": "full", "cue": "mention",
                    "mark": one.mark,
                });
                (one.id.clone(), own)
            })
            .collect();
        let list: List = serde_json::from_value(list.into()).unwrap();
        let comes = |all: &[Reminder]| -> Vec<String> {
            let all = all.iter().filter(|one| one.is_wanted(&list, 1_500));
            all.map(|one| one.id.clone()).collect()
        };
        let all = vec![one.clone(), other.clone()];
        // The phone was off at the moment of both.
        assert_eq!(comes(&all), [one.id.clone(), other.id.clone()]);
        let left = without(all.clone(), &one).unwrap();
        assert_eq!(comes(&left), std::slice::from_ref(&other.id));
        // Once is enough.
        assert_eq!(without(left.clone(), &one), None);
        // Its words have changed since the alarm was set, so that one is still to come.
        let old = Reminder {
            mark: one.mark ^ 1,
            ..one
        };
        assert_eq!(without(all, &old), None);
        assert_eq!(without(left, &other), Some(vec![]));
    }

    #[test]
    fn a_reminder_is_over_when_its_event_begins() {
        let mut one = Reminder::of(1_000, &notice());
        assert!(!one.is_over(1_500));
        assert!(one.is_over(2_000));
        one.until = None;
        assert!(one.is_over(1_000));
    }
}
