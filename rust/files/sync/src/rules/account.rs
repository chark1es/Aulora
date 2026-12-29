//! R12: what accounts for each revision a link has ever seen. Record order
//! decides nothing here: a listing carries no version and a head read may be
//! stale, so "recorded earlier" never means "older".

/// A revision whose bytes are not in the log: neither imported nor captured, nor
/// one of our own pushes', nor the original, nor from the history that was there
/// at linking.
#[derive(Clone, Debug, Default)]
pub struct Unheld {
    pub id: String,
    /// Every file version at which it was seen as head.
    pub versions: Vec<i64>,
    pub modified: Option<String>,
    /// Its own open item, if it has one.
    pub item: Option<Item>,
    /// The push whose interval it is a candidate of, and whether that interval
    /// is still open, which then names it.
    pub candidate_of: Option<String>,
    pub in_interval: bool,
    /// The gap that ended the attempts to capture it.
    pub lost: Option<String>,
    /// It was read with a session's bytes, so it may be our own.
    pub matched: bool,
}

/// Whether something still has to be done about a revision, and whether that
/// something is a person's or Drive's rather than a capture's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Nothing is owed: E2 shows it older, or a gap says for good why its bytes
    /// are not here.
    Closed,
    /// Owed. No gap has ended the attempts.
    Owed,
    /// A gap ended the attempts, and it may be newer than the pair. The gap does
    /// not make it safe to go over, so it stays owed.
    Doubted,
}

/// What a durable gap leaves of a revision. G2 says Drive no longer has it, and
/// Drive never deletes a head, so nothing can be gone over any more. Every other
/// reason leaves the revision where it was.
pub fn standing(explained: bool, lost: Option<&str>, doubtful: bool) -> Standing {
    match lost {
        _ if explained => Standing::Closed,
        None => Standing::Owed,
        Some("G2") => Standing::Closed,
        Some(_) if doubtful => Standing::Doubted,
        Some(_) => Standing::Closed,
    }
}

/// An owed item of a revision's own.
#[derive(Clone, Copy, Debug)]
pub struct Item {
    /// A pull has run since, and left the revision behind.
    pub settled: bool,
}

/// The versions between which one of our own writes landed, or may have. What
/// was head in there may have been displaced by it, not by someone in Drive.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    /// The version that confirmed the push's base.
    pub from: i64,
    /// The version its completion stated, if one did.
    pub to: Option<i64>,
}

impl Window {
    fn holds(&self, version: i64) -> bool {
        self.from < version && self.to.is_none_or(|to| version < to)
    }
}

/// The common pair's Drive side.
#[derive(Clone, Debug)]
pub struct Base {
    /// The version that confirmed it as head.
    pub version: i64,
    pub modified: Option<String>,
}

/// Proven older than the pair by E2 alone: head only below the version that
/// confirmed the pair, and never where a write of ours may have displaced it.
pub fn older(revision: &Unheld, base: &Base, windows: &[Window]) -> bool {
    let below = |v: &i64| *v < base.version && !windows.iter().any(|w| w.holds(*v));
    !revision.versions.is_empty() && revision.versions.iter().all(below)
}

/// Whether a revision that a pull left behind may be newer than the pair, so
/// that a push would go over it knowingly. Time only raises the doubt. For one
/// that was head, a later head that is another ends it. One that was only listed
/// has no version to compare, so no head read says anything about it: the read
/// may be stale, whatever its version.
pub fn doubtful(revision: &Unheld, base: &Base, newest: Option<(i64, &str)>) -> bool {
    if before(revision.modified.as_deref(), base.modified.as_deref()) {
        return false;
    }
    let Some(last) = revision.versions.iter().max() else {
        return true;
    };
    !newest.is_some_and(|(version, head)| version > *last && head != revision.id)
}

/// Whether one RFC 3339 time is known to come before another.
pub fn before(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((a.and_then(instant), b.and_then(instant)), (Some(a), Some(b)) if a < b)
}

/// Whether two times are the same instant, however each is written.
pub fn same_time(a: &str, b: &str) -> bool {
    matches!((instant(a), instant(b)), (Some(a), Some(b)) if a == b)
}

/// Milliseconds since 1970.
pub fn millis(text: &str) -> Option<i64> {
    instant(text).map(|(seconds, nanos)| seconds * 1000 + i64::from(nanos / 1_000_000))
}

/// The other way, as Drive writes times.
pub fn rfc3339(at: i64) -> String {
    let (day, of_day) = (at.div_euclid(86_400_000), at.rem_euclid(86_400_000));
    // Civil date from days, by eras of 400 years that start on 1 March.
    let since = day + 719_468;
    let era = since.div_euclid(146_097);
    let of_era = since.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = year_of_era + era * 400 + next;
    let (seconds, ms) = (of_day / 1000, of_day % 1000);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// Whether a time can be compared at all.
pub fn readable(text: &str) -> bool {
    instant(text).is_some()
}

/// Seconds and nanoseconds since 1970, or nothing for what cannot be read.
fn instant(text: &str) -> Option<(i64, u32)> {
    let digits = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        let plain = part.bytes().all(|b| b.is_ascii_digit());
        plain.then(|| part.parse().ok()).flatten()
    };
    let marks = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    let bytes = text.as_bytes();
    if marks.iter().any(|(at, mark)| bytes.get(*at) != Some(mark)) {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 7)?, digits(8, 10)?);
    let (hour, minute, second) = (digits(11, 13)?, digits(14, 16)?, digits(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let mut rest = text.get(19..)?;
    let mut nanos = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let end = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=9).contains(&end) {
            return None;
        }
        nanos = fraction[..end].parse::<u32>().ok()? * 10_u32.pow(9 - end as u32);
        rest = &fraction[end..];
    }
    let at = days(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some((at - offset(rest)?, nanos))
}

/// `Z`, or `±hh:mm`, in seconds.
fn offset(text: &str) -> Option<i64> {
    if text == "Z" {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (hours, minutes) = text.get(1..)?.split_once(':')?;
    let two = |part: &str| -> Option<i64> {
        let plain = part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
        plain.then(|| part.parse().ok()).flatten()
    };
    Some(sign * (two(hours)? * 3600 + two(minutes)? * 60))
}

/// Days since 1970 in the Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era = year.rem_euclid(400);
    let leap = of_era / 4 - of_era / 100;
    year.div_euclid(400) * 146_097 + of_era * 365 + leap + of_year - 719_468
}

#[cfg(test)]
mod tests;
