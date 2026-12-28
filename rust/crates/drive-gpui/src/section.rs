//! The parts of the first page, in the order in which people look for a file. There are no
//! folders, so what was used last, what others shared, and the channels lead to files.

use aulora_api::{
    Id,
    files::{File, FilePlace, Shelf},
};
use aulora_client_files::words::size;
use aulora_drive::Fresh;
use jiff::{Timestamp, tz::TimeZone};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Recent,
    Mine,
    /// What others gave this person by name.
    Shared,
    Channel(Id),
    Google,
    Deleted,
}

impl Section {
    /// The list that it is a part of. Google documents have one of their own.
    pub fn shelf(&self) -> Option<Shelf> {
        Some(match self {
            Self::Recent => Shelf::Recent,
            Self::Mine | Self::Shared => Shelf::Mine,
            Self::Channel(id) => Shelf::Channel(id.clone()),
            Self::Deleted => Shelf::Deleted,
            Self::Google => return None,
        })
    }

    /// Whether a file of that list belongs here.
    pub fn has(&self, file: &File, me: &Id) -> bool {
        match self {
            Self::Mine => file.owner == *me,
            Self::Shared => file.owner != *me,
            _ => true,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Mine => "My files",
            Self::Shared => "Shared with me",
            Self::Channel(_) => "Channel",
            Self::Google => "Google documents",
            Self::Deleted => "Deleted",
        }
    }

    /// Where something new goes that someone adds here.
    pub fn place(&self) -> FilePlace {
        match self {
            Self::Channel(id) => FilePlace::Channel(id.clone()),
            _ => FilePlace::Private,
        }
    }

    /// What to say if nothing is here.
    pub fn empty(&self) -> &'static str {
        match self {
            Self::Recent => "Files that you or others saved last show up here.",
            Self::Mine => "You have no files yet. Add one, or drop it here.",
            Self::Shared => "Nobody has shared a file with you by name yet.",
            Self::Channel(_) => "This channel has no files yet. Add one, or drop it here.",
            Self::Google => "Documents that you pick in Google Drive show up here.",
            Self::Deleted => "Nothing was deleted in the last 30 days.",
        }
    }
}

/// A day and a time as a list has it.
pub fn moment(at: i64, now: i64, zone: &TimeZone) -> String {
    let local = |at| {
        let time = Timestamp::from_millisecond(at).unwrap_or_default();
        time.to_zoned(zone.clone())
    };
    let (at, now) = (local(at), local(now));
    if at.date() == now.date() {
        at.strftime("%H:%M").to_string()
    } else if at.year() == now.year() {
        at.strftime("%-d %b").to_string()
    } else {
        at.strftime("%-d %b %Y").to_string()
    }
}

/// How old what is shown is. Nothing while it is true now.
pub fn age(fresh: &Fresh, now: i64, zone: &TimeZone) -> Option<String> {
    match fresh {
        Fresh::Now => None,
        Fresh::Loading => Some("Loading…".into()),
        Fresh::Old(at) => Some(format!("Offline. As of {}.", moment(*at, now, zone))),
        Fresh::Gone(why) => Some(why.clone()),
    }
}

/// The line under a file's name.
pub fn detail(file: &File, by: &str, now: i64, zone: &TimeZone) -> String {
    let size = size(u64::try_from(file.size).unwrap_or_default());
    format!("{by}, {}, {size}", moment(file.saved_at, now, zone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_as_short_as_they_can_be() {
        let zone = TimeZone::UTC;
        // 15 January 2027, 08:00.
        let now = 1_800_000_000_000;
        assert_eq!(moment(now, now, &zone), "08:00");
        assert_eq!(moment(now - 3 * 86_400_000, now, &zone), "12 Jan");
        assert_eq!(moment(now - 30 * 86_400_000, now, &zone), "16 Dec 2026");
        assert_eq!(age(&Fresh::Now, now, &zone), None);
        let old = age(&Fresh::Old(now), now, &zone).unwrap();
        assert_eq!(old, "Offline. As of 08:00.");
    }
}
