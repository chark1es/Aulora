//! The offline schedule behind Calendar and Meetings in the native shells. It
//! holds sample entries and this session's additions, and saves nothing.

mod date;
pub use date::{Date, TODAY, Time};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Kind {
    Meeting,
    Event,
    Deadline,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Meeting => "Meeting",
            Self::Event => "Event",
            Self::Deadline => "Deadline",
        }
    }
}

/// Part of one day. It never crosses midnight.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Span {
    pub start: Time,
    pub minutes: u16,
}

impl Span {
    pub const fn end(self) -> Time {
        Time(self.start.0 + self.minutes)
    }

    /// Such as "1 h 30 min".
    pub fn length(self) -> String {
        match (self.minutes / 60, self.minutes % 60) {
            (0, minutes) => format!("{minutes} min"),
            (hours, 0) => format!("{hours} h"),
            (hours, minutes) => format!("{hours} h {minutes} min"),
        }
    }
}

/// Unique within one schedule.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct EntryId(pub usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: EntryId,
    pub kind: Kind,
    pub title: String,
    pub date: Date,
    /// `None` lasts all day.
    pub span: Option<Span>,
    /// Empty when nobody named one.
    pub place: String,
    pub people: &'static [&'static str],
    pub notes: &'static str,
    /// Added in this session, not part of the sample.
    pub added: bool,
}

impl Entry {
    /// Whether each word of `query` appears in the title, the place or a
    /// person's name. A blank query matches every entry.
    pub fn matches(&self, query: &str) -> bool {
        let text = format!("{}\n{}\n{}", self.title, self.place, self.people.join("\n"));
        let text = text.to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }

    /// Reading order. All-day entries come before timed ones.
    fn order(&self) -> (Date, Option<Time>) {
        (self.date, self.span.map(|span| span.start))
    }
}

/// What someone typed for an entry they are adding.
#[derive(Debug, Copy, Clone)]
pub struct New<'a> {
    pub kind: Kind,
    pub title: &'a str,
    pub place: &'a str,
    pub date: Date,
    /// Read only when `minutes` is set.
    pub start: &'a str,
    /// `None` lasts all day.
    pub minutes: Option<u16>,
}

/// Why an entry can't be added.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// It has no title.
    Title,
    /// The start isn't a time.
    Start,
    /// It would run past midnight.
    Midnight,
}

/// Month, day, then a start and a length in minutes.
type When = (i32, i32, Option<(u16, u16)>);
type Sample = (
    When,
    Kind,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);

const fn at(hour: u16, minute: u16, length: u16) -> Option<(u16, u16)> {
    Some((hour * 60 + minute, length))
}

/// Dates agree with the Q3 roadmap and with Chat: the offline maps beta is due
/// July 12, six days before the field trip.
const SAMPLE: [Sample; 13] = [
    (
        (6, 15, at(10, 0, 45)),
        Kind::Meeting,
        "Field guide cover review",
        "#design-review",
        &["Mira Solen", "Eli Rowan"],
        "Choose the cover, then reuse its palette for the maps.",
    ),
    (
        (6, 18, at(14, 0, 30)),
        Kind::Meeting,
        "Trail guide call",
        "Phone",
        &["Nina Vale", "Theo Park"],
        "Walk through the test route with the trail guides.",
    ),
    (
        (6, 24, at(11, 0, 30)),
        Kind::Meeting,
        "Roadmap sync",
        "#product",
        &["Nina Vale", "Eli Rowan", "Theo Park"],
        "Check the July 12 beta date against the field trip.",
    ),
    (
        (6, 24, at(15, 0, 45)),
        Kind::Meeting,
        "Map contour review",
        "#design-review",
        &["Mira Solen", "Theo Park"],
        "Compare line weights on the northern loop switchbacks.",
    ),
    (
        (6, 30, None),
        Kind::Deadline,
        "Finish the packing list",
        "",
        &["Nina Vale"],
        "The list is in Notes.",
    ),
    (
        (7, 2, at(13, 0, 60)),
        Kind::Meeting,
        "Route sharing kickoff",
        "#engineering",
        &["Eli Rowan", "Mira Solen"],
        "Agree on what the first version shares.",
    ),
    (
        (7, 8, at(10, 0, 30)),
        Kind::Meeting,
        "Offline maps check-in",
        "#engineering",
        &["Theo Park", "Eli Rowan"],
        "List what still blocks the beta.",
    ),
    (
        (7, 12, None),
        Kind::Deadline,
        "Offline maps beta",
        "",
        &["Theo Park"],
        "Leaves six days to test before the field trip.",
    ),
    (
        (7, 16, at(15, 0, 45)),
        Kind::Meeting,
        "Field trip briefing",
        "Studio",
        &["Nina Vale", "Mira Solen", "Theo Park", "Eli Rowan"],
        "Go over the route, the packing list and who carries the paper map.",
    ),
    (
        (7, 17, at(16, 0, 60)),
        Kind::Event,
        "Pack and charge devices",
        "Studio",
        &["Mira Solen", "Theo Park"],
        "Download the full map pack on both platforms first.",
    ),
    (
        (7, 18, None),
        Kind::Event,
        "Ridgeline field trip",
        "Northern loop trailhead",
        &["Nina Vale", "Mira Solen", "Theo Park", "Eli Rowan"],
        "Test offline maps along the whole loop.",
    ),
    (
        (7, 21, at(11, 0, 45)),
        Kind::Meeting,
        "Field trip review",
        "#product",
        &["Nina Vale", "Mira Solen", "Theo Park", "Eli Rowan"],
        "Sort what we found into fixes and later work.",
    ),
    (
        (7, 28, at(14, 0, 30)),
        Kind::Meeting,
        "Field guide redesign check-in",
        "#design-review",
        &["Mira Solen", "Eli Rowan"],
        "Nine days before the August 6 target.",
    ),
];

/// Entries in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule(Vec<Entry>);

impl Default for Schedule {
    fn default() -> Self {
        let mut entries: Vec<_> = SAMPLE
            .into_iter()
            .enumerate()
            .map(
                |(id, ((month, day, span), kind, title, place, people, notes))| Entry {
                    id: EntryId(id),
                    kind,
                    title: title.into(),
                    date: Date::new(2026, month, day),
                    span: span.map(|(start, minutes)| Span {
                        start: Time(start),
                        minutes,
                    }),
                    place: place.into(),
                    people,
                    notes,
                    added: false,
                },
            )
            .collect();
        entries.sort_by_key(Entry::order);
        Self(entries)
    }
}

impl Schedule {
    pub fn entries(&self) -> &[Entry] {
        &self.0
    }

    pub fn entry(&self, id: EntryId) -> Option<&Entry> {
        self.0.iter().find(|entry| entry.id == id)
    }

    pub fn on(&self, date: Date) -> &[Entry] {
        let start = self.0.partition_point(|entry| entry.date < date);
        let end = self.0.partition_point(|entry| entry.date <= date);
        &self.0[start..end]
    }

    /// Meetings matching `query`, from today on unless `past` is set.
    pub fn meetings<'a>(&'a self, query: &'a str, past: bool) -> impl Iterator<Item = &'a Entry> {
        self.0.iter().filter(move |entry| {
            entry.kind == Kind::Meeting && (past || entry.date >= TODAY) && entry.matches(query)
        })
    }

    /// Adds an entry after others that start with it. It invites nobody.
    pub fn add(&mut self, new: New<'_>) -> Result<EntryId, Invalid> {
        let title = new.title.trim();
        if title.is_empty() {
            return Err(Invalid::Title);
        }
        let span = match new.minutes {
            None => None,
            Some(minutes) => {
                let start = Time::parse(new.start).ok_or(Invalid::Start)?;
                if minutes > date::MIDNIGHT - start.0 {
                    return Err(Invalid::Midnight);
                }
                Some(Span { start, minutes })
            }
        };
        // Entries are never removed, so the count is always a free ID.
        let id = EntryId(self.0.len());
        let entry = Entry {
            id,
            kind: new.kind,
            title: title.into(),
            date: new.date,
            span,
            place: new.place.trim().into(),
            people: &[],
            notes: "",
            added: true,
        };
        let order = entry.order();
        let index = self.0.partition_point(|other| other.order() <= order);
        self.0.insert(index, entry);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<&'a str> {
        entries.into_iter().map(|e| e.title.as_str()).collect()
    }

    fn new<'a>(title: &'a str, start: &'a str, minutes: Option<u16>) -> New<'a> {
        New {
            kind: Kind::Meeting,
            title,
            place: "",
            date: TODAY,
            start,
            minutes,
        }
    }

    #[test]
    fn sample_is_ordered_and_leads_up_to_the_field_trip() {
        let schedule = Schedule::default();
        let entries = schedule.entries();
        assert!(entries.is_sorted_by_key(Entry::order));
        for (i, entry) in entries.iter().enumerate() {
            assert!(entries[..i].iter().all(|other| other.id != entry.id));
            assert_eq!(schedule.entry(entry.id), Some(entry));
            assert!(!entry.added);
        }
        assert_eq!(
            titles(schedule.on(TODAY)),
            ["Roadmap sync", "Map contour review"]
        );
        let sync = schedule.on(TODAY)[0].span.unwrap();
        assert_eq!(sync.start.to_string(), "11:00");
        assert_eq!(sync.end().to_string(), "11:30");
        let beta = Date::new(2026, 7, 12);
        assert_eq!(titles(schedule.on(beta)), ["Offline maps beta"]);
        assert_eq!(titles(schedule.on(beta.plus(6))), ["Ridgeline field trip"]);
        assert!(schedule.on(beta.plus(1)).is_empty());
    }

    #[test]
    fn meetings_start_today_and_filter_by_title_place_or_person() {
        let schedule = Schedule::default();
        let upcoming: Vec<_> = schedule.meetings("", false).collect();
        assert_eq!(upcoming[0].title, "Roadmap sync");
        assert!(upcoming.iter().all(|e| e.kind == Kind::Meeting));
        assert_eq!(schedule.meetings("", true).count(), upcoming.len() + 2);
        let find = |query| titles(schedule.meetings(query, false));
        assert_eq!(
            find("FIELD trip"),
            ["Field trip briefing", "Field trip review"]
        );
        assert_eq!(find("studio mira"), ["Field trip briefing"]);
        assert_eq!(find("trail guide"), [""; 0]);
        assert_eq!(
            titles(schedule.meetings("trail guide", true)),
            ["Trail guide call"]
        );
    }

    #[test]
    fn additions_sort_into_their_day() {
        let mut schedule = Schedule::default();
        let count = schedule.entries().len();
        let late = schedule.add(new(" Call Liv ", "11", Some(90))).unwrap();
        schedule.add(new("Stand-up", "9:15", Some(30))).unwrap();
        schedule.add(new("Focus day", "not read", None)).unwrap();
        assert_eq!(
            titles(schedule.on(TODAY)),
            [
                "Focus day",
                "Stand-up",
                "Roadmap sync",
                "Call Liv",
                "Map contour review"
            ]
        );
        let entry = schedule.entry(late).unwrap();
        assert!(entry.added && entry.people.is_empty());
        assert_eq!(entry.span.unwrap().length(), "1 h 30 min");
        assert_eq!(schedule.entries().len(), count + 3);
    }

    #[test]
    fn invalid_additions_change_nothing() {
        let mut schedule = Schedule::default();
        for (entry, reason) in [
            (new("  ", "x", Some(30)), Invalid::Title),
            (new("Call", "x", Some(30)), Invalid::Start),
            (new("Call", "23:31", Some(30)), Invalid::Midnight),
        ] {
            assert_eq!(schedule.add(entry), Err(reason));
        }
        assert_eq!(schedule, Schedule::default());
        let last = schedule.add(new("Call", "23:30", Some(30))).unwrap();
        let end = schedule.entry(last).unwrap().span.unwrap().end();
        assert_eq!(end.to_string(), "00:00");
    }
}
