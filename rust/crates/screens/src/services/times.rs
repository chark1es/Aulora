//! Days and clock times to choose from lists, so that nobody has to write one.

use aulora_client_connections::day::{Date, clock};

use crate::{asking::Choice, view::Action};

/// How many days stand in the first list, before the months.
const NEAR: i32 = 14;
const STEP: u16 = 5;

/// Days, and the months that have more of them.
pub(super) struct DayList<'a> {
    pub today: Date,
    pub chosen: Option<Date>,
    /// The first and the last one that can be chosen.
    pub from: Date,
    pub last: Date,
    /// Where the list begins, for example today.
    pub near: Date,
    pub set: &'a dyn Fn(Date) -> Action,
    /// Offers the days of the month that begins with this one.
    pub month: &'a dyn Fn(Date) -> Action,
}

impl DayList<'_> {
    fn day(&self, day: Date) -> Choice {
        Choice::new(
            day.near(self.today),
            self.chosen == Some(day),
            (self.set)(day),
        )
    }

    fn fits(&self, day: Date) -> bool {
        (self.from..=self.last).contains(&day)
    }

    /// All of one month, or where to begin.
    pub fn offer(&self, month: Option<Date>) -> Vec<Choice> {
        match month {
            Some(month) => self.of_month(month),
            None => self.all(),
        }
    }

    /// Two weeks, and then the months after and before them.
    fn all(&self) -> Vec<Choice> {
        let near = (0..NEAR).map(|at| self.near.plus(at));
        let near = near.filter(|day| self.fits(*day)).map(|day| self.day(day));
        let is_near = |day: Date| (0..NEAR).contains(&self.near.until(day));
        let first = self.near.plus(NEAR).month_start();
        let month = |month: Date| {
            let name = format!("{} {}", month.month_name(), month.parts().0);
            let own = self.chosen.filter(|day| !is_near(*day));
            let is_chosen = own.is_some_and(|day| day.month_start() == month);
            let mut choice = Choice::new(name, is_chosen, (self.month)(month));
            choice.detail = "All of its days".to_owned();
            choice
        };
        let after = (0..).map(|at| first.plus_months(at));
        let after = after.take_while(|month| *month <= self.last).map(month);
        let before = (1..).map(|at| first.plus_months(-at));
        let before = before.take_while(|month| month.plus_months(1).plus(-1) >= self.from);
        // The month of the near days can have some before them.
        let has_earlier = self.from < self.near;
        let before = before.filter(|month| has_earlier && *month < self.near);
        let before = before.map(month);
        near.chain(after).chain(before).collect()
    }

    fn of_month(&self, month: Date) -> Vec<Choice> {
        let (first, next) = (month.month_start(), month.month_start().plus_months(1));
        let days = (0..first.until(next)).map(|at| first.plus(at));
        let days = days.filter(|day| self.fits(*day));
        days.map(|day| self.day(day)).collect()
    }
}

/// All hours of a day. `chosen` is in minutes after midnight.
pub(super) fn hours(chosen: u16, hour: impl Fn(u16) -> Action) -> Vec<Choice> {
    let hours = (0..24).map(|at| Choice::new(clock(at * 60), chosen / 60 == at, hour(at)));
    hours.collect()
}

/// The minutes of an hour in steps, with the one that is chosen now, also if it is none of them.
pub(super) fn minutes(hour: u16, chosen: u16, set: impl Fn(u16) -> Action) -> Vec<Choice> {
    let mut all: Vec<u16> = (0..60 / STEP).map(|at| hour * 60 + at * STEP).collect();
    if chosen / 60 == hour && !all.contains(&chosen) {
        all.push(chosen);
        all.sort_unstable();
    }
    let all = all.into_iter();
    all.map(|at| Choice::new(clock(at), at == chosen, set(at)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(all: &[Choice]) -> Vec<&str> {
        all.iter().map(|one| one.label.as_str()).collect()
    }

    #[test]
    fn a_day_is_near_or_in_a_month() {
        let day = |text: &str| Date::parse(text).unwrap();
        let days = DayList {
            today: day("2027-01-15"),
            chosen: Some(day("2027-03-02")),
            from: day("2026-12-20"),
            last: day("2027-03-10"),
            near: day("2027-01-15"),
            set: &|_| Action::Back,
            month: &|_| Action::Back,
        };
        let all = days.all();
        let names = labels(&all);
        assert_eq!(names[..2], ["Today", "Tomorrow"]);
        let months = [
            "January 2027",
            "February 2027",
            "March 2027",
            "December 2026",
        ];
        assert_eq!(names[14..], months);
        let chosen: Vec<_> = all.iter().filter(|one| one.is_chosen).collect();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].label, "March 2027");
        assert_eq!(days.of_month(day("2027-03-01")).len(), 10);
        assert_eq!(days.of_month(day("2026-12-01")).len(), 12);
        // Whoever can't choose a day before today sees each month once.
        let days = DayList {
            today: day("2027-01-25"),
            from: day("2027-01-25"),
            near: day("2027-01-25"),
            ..days
        };
        let all = days.all();
        assert_eq!(labels(&all)[14..], ["February 2027", "March 2027"]);
    }

    #[test]
    fn an_odd_minute_stays_among_the_choices() {
        let all = minutes(9, 9 * 60 + 7, |_| Action::Back);
        assert_eq!(labels(&all)[..3], ["09:00", "09:05", "09:07"]);
        assert_eq!(minutes(10, 9 * 60 + 7, |_| Action::Back).len(), 12);
        assert_eq!(hours(545, |_| Action::Back).len(), 24);
    }
}
