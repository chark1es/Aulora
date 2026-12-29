//! What the app and its process for pushes have in common: a folder, and how a notice looks.
//!
//! Both need the group in the owner's profile. Without it, as in a simulator, the app keeps its
//! files for itself, and iOS shows a text without content for each push.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use aulora_account::{Chance, Here, Now};
use aulora_client_notices::{Cue, Notice};
use aulora_screens::{
    alerts::{KeptFile, Version},
    apart::Ledgers,
};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{
    NSDate, NSDateFormatter, NSDateFormatterStyle, NSDictionary, NSFileManager, NSLocale, NSString,
    NSTimeZone,
};
use objc2_user_notifications::{UNMutableNotificationContent, UNNotificationSound};

/// iOS takes it for the keychain too.
pub const GROUP: &str = "group.dev.spwnd.aulora";

// What comes along with a notice, for whoever touches it.
pub const ID: &str = "notice";
pub const PLACE: &str = "place";
/// It came with a push, so the app that is in front has its own word for it.
pub const PUSHED: &str = "pushed";

/// The moment of a reminder and its mark, by which the app knows again what iOS has.
pub const REMINDER: &str = "reminder";

/// Where it stands who is signed in, for the other process. Nothing without the group.
pub fn here() -> Option<Here> {
    Some(Here::new(folder()?.join("signed-in")))
}

/// Where both can write. Nothing without the group.
pub fn folder() -> Option<PathBuf> {
    let group = NSString::from_str(GROUP);
    let files = NSFileManager::defaultManager();
    let url = files.containerURLForSecurityApplicationGroupIdentifier(&group)?;
    Some(PathBuf::from(url.path()?.to_string()).join("notices"))
}

pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

pub const CHANCE: Chance = Chance {
    unit: || {
        random().map_or(0.5, |bytes| {
            f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX)
        })
    },
    bytes: random,
};

/// Milliseconds that go on while the phone sleeps. `Instant` stands still then.
pub fn ticks() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a clock that every iOS has, and a valid place for the answer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1000 + time.tv_nsec as u64 / 1_000_000
}

pub fn now() -> Now {
    let unix = SystemTime::now().duration_since(UNIX_EPOCH);
    Now {
        ticks: ticks(),
        unix: unix.map_or(0, |since| since.as_millis() as i64),
    }
}

/// How many minutes the local time is ahead of UTC.
pub fn zone() -> i32 {
    (NSTimeZone::localTimeZone().secondsFromGMT() / 60) as i32
}

/// How many milliseconds the phone's clocks are ahead of UTC at a moment.
pub fn offset(at: i64) -> i64 {
    let date = NSDate::dateWithTimeIntervalSince1970(at as f64 / 1000.);
    NSTimeZone::localTimeZone().secondsFromGMTForDate(&date) as i64 * 1000
}

/// What the zone is called, such as `Europe/Berlin`.
pub fn zone_name() -> String {
    NSTimeZone::localTimeZone().name().to_string()
}

/// The region that somebody has chosen for numbers and days, such as `de_DE`. The language of the
/// app can be another one.
pub fn region() -> String {
    NSLocale::currentLocale().localeIdentifier().to_string()
}

/// In one step, so that the other process never finds half of it.
pub fn write(file: &Path, text: &str) {
    let part = file.with_extension("part");
    if fs::write(&part, text).is_ok() {
        let _ = fs::rename(part, file);
    }
}

/// What the app keeps of its settings, for the next start and for the other process.
pub fn kept(folder: &Path) -> KeptFile {
    KeptFile::new(folder.join("notices.json"))
}

/// The two files of an account. Each process writes only its own.
pub struct Files(pub PathBuf);

impl Files {
    pub fn of_app(&self, owner: &str) -> PathBuf {
        self.0.join(format!("app-{owner}"))
    }

    pub fn of_pushes(&self, owner: &str) -> PathBuf {
        self.0.join(format!("push-{owner}"))
    }
}

impl Ledgers for Files {
    fn read(&self, owner: &str) -> [String; 2] {
        [self.of_app(owner), self.of_pushes(owner)]
            .map(|file| fs::read_to_string(file).unwrap_or_default())
    }

    fn write(&self, owner: &str, text: &str) {
        write(&self.of_pushes(owner), text);
    }
}

/// A text in what came along with a notice.
pub fn text(from: &NSDictionary, name: &str) -> Option<String> {
    let name = NSString::from_str(name);
    let found = from.objectForKey(&name)?;
    Some(found.downcast::<NSString>().ok()?.to_string())
}

fn own(from: &NSDictionary) -> Option<Retained<NSDictionary>> {
    let name = NSString::from_str("aulora");
    from.objectForKey(&name)?.downcast::<NSDictionary>().ok()
}

/// The server and the ID in a push.
pub fn push(from: &NSDictionary) -> Option<(String, String)> {
    let own = own(from)?;
    Some((text(&own, "serverId")?, text(&own, "messageId")?))
}

/// What a push says that it is about, by the names in `PushKind`.
pub fn push_kind(from: &NSDictionary) -> Option<String> {
    let own = own(from)?;
    text(&own, "kind")
}

/// Which reminder came along with it, if it is one.
pub fn reminder(from: &NSDictionary) -> Option<Version> {
    let own = text(from, REMINDER)?;
    let (at, mark) = own.split_once(' ')?;
    Some(Version {
        id: text(from, ID)?,
        at: at.parse().ok()?,
        mark: mark.parse().ok()?,
    })
}

/// Makes `content` say what the notice says. `more` comes along with it.
pub fn fill(content: &UNMutableNotificationContent, notice: &Notice, more: Option<(&str, &str)>) {
    let mut body = notice.body.clone();
    if let Some(at) = notice.when {
        let at = NSDate::dateWithTimeIntervalSince1970(at as f64 / 1000.);
        let at = NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
            &at,
            NSDateFormatterStyle::MediumStyle,
            NSDateFormatterStyle::ShortStyle,
        );
        body = if body.is_empty() {
            at.to_string()
        } else {
            format!("{body} {at}")
        };
    }
    content.setTitle(&NSString::from_str(&notice.title));
    content.setBody(&NSString::from_str(&body));
    content.setThreadIdentifier(&NSString::from_str(&notice.group));
    let sound = match notice.cue {
        Some(Cue::Ring) => Some(UNNotificationSound::defaultRingtoneSound()),
        Some(_) => Some(UNNotificationSound::defaultSound()),
        None => None,
    };
    content.setSound(sound.as_deref());
    let place = serde_json::to_string(&notice.place).unwrap_or_default();
    let mut along = vec![(ID, notice.id.as_str()), (PLACE, &place)];
    along.extend(more);
    let (names, values): (Vec<_>, Vec<_>) = along
        .into_iter()
        .map(|(name, value)| (NSString::from_str(name), NSString::from_str(value)))
        .unzip();
    let names: Vec<&NSString> = names.iter().map(|name| &**name).collect();
    let values: Vec<&NSString> = values.iter().map(|value| &**value).collect();
    let along = NSDictionary::from_slices(&names, &values);
    // SAFETY: the same dictionary. Whoever reads it looks at the type of each thing in it, and
    // iOS takes texts.
    unsafe {
        let along = Retained::cast_unchecked::<NSDictionary<AnyObject, AnyObject>>(along);
        content.setUserInfo(&along);
    }
}
