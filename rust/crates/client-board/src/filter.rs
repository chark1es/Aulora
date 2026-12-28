//! Which cards of an open board are shown.
use aulora_api::{
    Id,
    board::{CardSummary, Priority},
};
use std::collections::BTreeSet;

/// Choices inside one part widen the result, and separate parts narrow it, as
/// in `SearchCards`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Part of the title. The server also searches the descriptions.
    pub text: String,
    pub assignees: BTreeSet<Id>,
    /// Also cards that nobody has.
    pub unassigned: bool,
    pub labels: BTreeSet<String>,
    pub priorities: Vec<Priority>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
            && self.assignees.is_empty()
            && !self.unassigned
            && self.labels.is_empty()
            && self.priorities.is_empty()
    }

    pub fn shows(&self, card: &CardSummary) -> bool {
        let text = self.text.trim().to_lowercase();
        let nobody = self.unassigned && card.assignees.is_empty();
        let anybody = self.assignees.is_empty() && !self.unassigned;
        card.title.to_lowercase().contains(&text)
            && (anybody || nobody || card.assignees.iter().any(|id| self.assignees.contains(id)))
            && (self.labels.is_empty() || card.labels.iter().any(|id| self.labels.contains(id)))
            && (self.priorities.is_empty() || self.priorities.contains(&card.priority))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{id, summary};

    #[test]
    fn parts_narrow_and_choices_widen() {
        let mut card = summary("a", "todo");
        card.title = "Repair the Überdachung".into();
        card.labels = vec!["wood".into()];
        card.priority = Priority::High;
        let nobody = card.clone();
        card.assignees = vec![id("mira")];
        let filter = Filter::default();
        assert!(filter.is_empty() && filter.shows(&card));

        let by = |change: &dyn Fn(&mut Filter)| {
            let mut filter = Filter::default();
            change(&mut filter);
            assert!(!filter.is_empty());
            (filter.shows(&card), filter.shows(&nobody))
        };
        assert_eq!(by(&|f| f.text = " überD ".into()), (true, true));
        assert_eq!(by(&|f| f.text = "roof".into()), (false, false));
        assert_eq!(by(&|f| f.unassigned = true), (false, true));
        let people = |f: &mut Filter| f.assignees = [id("mira"), id("theo")].into();
        assert_eq!(by(&people), (true, false));
        let both = |f: &mut Filter| {
            people(f);
            f.unassigned = true;
        };
        assert_eq!(by(&both), (true, true));
        assert_eq!(by(&|f| f.labels = ["stone".into()].into()), (false, false));
        let several = |f: &mut Filter| {
            f.labels = ["stone".into(), "wood".into()].into();
            f.priorities = vec![Priority::High, Priority::Urgent];
        };
        assert_eq!(by(&several), (true, true));
        let one_misses = |f: &mut Filter| {
            several(f);
            f.priorities = vec![Priority::Low];
        };
        assert_eq!(by(&one_misses), (false, false));
    }
}
