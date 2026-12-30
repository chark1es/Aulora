//! What boards say in words that both phones share: days, times and priorities.

use aulora_api::board::Priority;
use aulora_boards::{Form, FormState, Fresh};
use aulora_client_board::day::{day_of, days_left};

/// From the least to the most urgent, as they are offered.
pub const PRIORITIES: [Priority; 5] = [
    Priority::None,
    Priority::Low,
    Priority::Medium,
    Priority::High,
    Priority::Urgent,
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn priority(priority: Priority) -> &'static str {
    match priority {
        Priority::None => "No priority",
        Priority::Low => "Low",
        Priority::Medium => "Medium",
        Priority::High => "High",
        Priority::Urgent => "Urgent",
    }
}

pub fn many(count: usize, one: &str, more: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {more}")
    }
}

/// `Oct 4`, with the year if it is another one than now. `at` is a start or a due date.
pub fn day(at: i64, now: i64) -> String {
    let (day, today) = (day_of(at), day_of(now));
    let mut parts = day.split('-');
    let year = parts.next().unwrap_or_default();
    let month = parts.next().and_then(|month| month.parse::<usize>().ok());
    let month = month.and_then(|month| MONTHS.get(month.checked_sub(1)?));
    let number = parts.next().and_then(|number| number.parse::<u8>().ok());
    let (Some(month), Some(number)) = (month, number) else {
        return day;
    };
    if today.starts_with(year) {
        format!("{month} {number}")
    } else {
        format!("{month} {number}, {year}")
    }
}

/// When a card is due, and whether that is over.
pub fn due(at: i64, now: i64) -> (String, bool) {
    let left = days_left(at, now);
    let words = match left {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ => day(at, now),
    };
    (words, left < 0)
}

/// Time on a card, to the minute.
pub fn duration(ms: i64) -> String {
    let minutes = ms / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "less than a minute".into(),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// `5 min ago`, or the day. Both times are the server's.
pub fn ago(at: i64, now: i64) -> String {
    let minutes = (now - at).max(0) / 60_000;
    match minutes {
        0 => "a moment ago".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => day(at, now),
    }
}

/// How old what is shown is, or why nothing is. Nothing while it is current. `is_coming` as long as
/// there is a connection, or the phone is still looking whether it has it.
pub fn freshness(fresh: &Fresh, is_coming: bool, now: i64) -> Option<String> {
    match fresh {
        Fresh::Now => None,
        Fresh::Old(at) => Some(format!("Last updated {}", ago(*at, now))),
        Fresh::Loading if is_coming => Some("Loading…".into()),
        Fresh::Loading => Some("This isn’t on this phone. It needs a connection.".into()),
        Fresh::Gone(why) => Some(why.clone()),
    }
}

/// How far a text is that someone writes, and whether it needs them.
pub fn state(form: Option<&Form>) -> Option<(String, bool)> {
    Some(match &form?.state {
        FormState::Writing => ("Not saved yet".into(), false),
        FormState::Saving => ("Saving…".into(), false),
        FormState::Contested => ("Someone else changed this while you wrote.".into(), true),
        FormState::Earlier => (
            "You wrote another text here before, and Aulora could only read it now.".into(),
            true,
        ),
        FormState::Refused(why) => (why.clone(), true),
        FormState::Unsure => (
            "Aulora was closed while this was being saved, so it may be there already.".into(),
            true,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_client_board::{Writing, day::due_on};

    /// 28 December 2026, at noon.
    const NOW: i64 = 1_798_459_200_000;

    #[test]
    fn a_day_is_said_as_people_do() {
        let said = |day: &str| due(due_on(day).unwrap(), NOW);
        assert_eq!(said("2026-12-28"), ("Today".into(), false));
        assert_eq!(said("2026-12-29"), ("Tomorrow".into(), false));
        assert_eq!(said("2026-12-27"), ("Yesterday".into(), true));
        assert_eq!(said("2026-10-04"), ("Oct 4".into(), true));
        assert_eq!(said("2027-01-02"), ("Jan 2, 2027".into(), false));
    }

    #[test]
    fn time_is_said_to_the_minute() {
        for (minutes, words) in [
            (0, "less than a minute"),
            (5, "5 min"),
            (120, "2 h"),
            (61, "1 h 1 min"),
        ] {
            assert_eq!(duration(minutes * 60_000 + 59_000), words);
        }
    }

    #[test]
    fn what_needs_someone_says_so() {
        let form = |state| Form {
            writing: Writing::new(""),
            state,
            earlier: vec![],
        };
        let needs = |state| super::state(Some(&form(state))).unwrap().1;
        assert!(!needs(FormState::Writing) && !needs(FormState::Saving));
        assert!(needs(FormState::Contested) && needs(FormState::Unsure));
        assert!(needs(FormState::Earlier));
        assert!(needs(FormState::Refused("Too long.".into())));
        assert_eq!(super::state(None), None);
    }

    #[test]
    fn only_a_connection_brings_what_isnt_here() {
        let said = |fresh, online| freshness(&fresh, online, NOW);
        assert_eq!(said(Fresh::Now, false), None);
        let old = said(Fresh::Old(NOW - 300_000), false);
        assert_eq!(old.as_deref(), Some("Last updated 5 min ago"));
        let old = said(Fresh::Old(NOW - 86_400_000), true);
        assert_eq!(old.as_deref(), Some("Last updated Dec 27"));
        let offline = said(Fresh::Loading, false).unwrap();
        assert!(offline.contains("connection"));
        assert_ne!(said(Fresh::Loading, true).unwrap(), offline);
        let gone = said(Fresh::Gone("Deleted.".into()), true);
        assert_eq!(gone.as_deref(), Some("Deleted."));
    }
}
