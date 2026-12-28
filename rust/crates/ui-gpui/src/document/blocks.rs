//! The roadmap's text blocks. Rendering and Find share one reading order, so a
//! match index always names the block that draws it.
use super::*;
use std::{cell::Cell, rc::Rc};

pub(super) const TITLE: &str = "Q3 roadmap";
pub(super) const AUTHOR: &str = "Nina Vale";
pub(super) const PERIOD: &str = "July – September 2026";
pub(super) const INTRODUCTION: &str = "This quarter, we’re taking Ridgeline off the grid. Hikers should be able to plan a route, save a map, and find their way back without a signal.";
pub(super) const MILESTONES: &str = "Launch milestones";
pub(super) const COLUMNS: usize = 3;
/// Cells, then the owner's portrait. The header row has none.
pub(super) type Milestone = ([&'static str; COLUMNS], &'static str);
pub(super) const ROWS: [Milestone; 4] = [
    (["Deliverable", "Owner", "Target date"], ""),
    (["Offline maps beta", "Theo", "Jul 12"], "theo"),
    (["Field guide redesign", "Mira", "Aug 6"], "mira"),
    (["Route sharing", "Eli", "Sep 15"], "eli"),
];
pub(super) const FIELD_TRIP: &str = "Before the field trip";
pub(super) const TASKS: [(bool, &str); 2] = [
    (true, "Confirm the test route with our trail guides"),
    (false, "Download the full map pack on both mobile platforms"),
];

pub(super) const TITLE_AT: usize = 0;
pub(super) const AUTHOR_AT: usize = 1;
pub(super) const PERIOD_AT: usize = 2;
pub(super) const INTRODUCTION_AT: usize = 3;
pub(super) const MILESTONES_AT: usize = 4;
pub(super) const ROWS_AT: usize = 5;
pub(super) const FIELD_TRIP_AT: usize = ROWS_AT + ROWS.len() * COLUMNS;
pub(super) const TASKS_AT: usize = FIELD_TRIP_AT + 1;

pub(crate) fn blocks() -> impl Iterator<Item = &'static str> {
    [TITLE, AUTHOR, PERIOD, INTRODUCTION, MILESTONES]
        .into_iter()
        .chain(ROWS.into_iter().flat_map(|(cells, _)| cells))
        .chain([FIELD_TRIP])
        .chain(TASKS.into_iter().map(|(_, text)| text))
}

/// Blocks containing `query`, in reading order. The caller trims and
/// lowercases the query. An empty one matches nothing.
pub(crate) fn paper_matches(query: &str) -> Vec<usize> {
    if query.is_empty() {
        return vec![];
    }
    blocks()
        .enumerate()
        .filter(|(_, text)| text.to_lowercase().contains(query))
        .map(|(index, _)| index)
        .collect()
}

/// The block waiting to be scrolled into view.
#[derive(Default, Clone)]
pub(super) struct Reveal(Rc<Cell<Option<usize>>>);

impl Paper {
    /// Measures the block Find wants, in the frame that draws it. The scroll
    /// area has this frame's bounds by then, so a first draw and a find bar
    /// that has just opened are both accounted for.
    pub(super) fn tracker(&self, index: usize) -> Option<Canvas<()>> {
        if self.reveal.0.get() != Some(index) {
            return None;
        }
        let reveal = self.reveal.clone();
        let scroll = self.scroll.clone();
        let tracker = canvas(
            move |block, w, cx| {
                if reveal.0.take() != Some(index) {
                    return;
                }
                let view = scroll.bounds();
                if view.top() <= block.top() && block.bottom() <= view.bottom() {
                    return;
                }
                let room = (view.size.height - block.size.height).max(px(0.));
                let lead = (view.size.height / 3.).min(room);
                let mut offset = scroll.offset();
                offset.y = (offset.y + view.top() + lead - block.top())
                    .clamp(-scroll.max_offset().y, px(0.));
                scroll.set_offset(offset);
                // This frame already placed the page at the old offset.
                w.defer(cx, |w, _| w.refresh());
            },
            |_, _, _, _| (),
        );
        Some(tracker.absolute().inset_0())
    }
}

impl Shell {
    /// Scrolls a block into view on the next draw. The caller notifies.
    pub(crate) fn show_paper_match(&self, tab: Tab, index: usize) {
        if let Some(paper) = self.views.papers.get(&tab) {
            paper.reveal.0.set(Some(index));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn matches_follow_reading_order() {
        assert!(paper_matches("").is_empty());
        assert!(paper_matches("nothing here").is_empty());
        assert_eq!(paper_matches("q3"), [TITLE_AT]);
        assert_eq!(paper_matches("nina"), [AUTHOR_AT]);
        assert_eq!(paper_matches("september"), [PERIOD_AT]);
        assert_eq!(paper_matches("milestones"), [MILESTONES_AT]);
        assert_eq!(paper_matches("jul 12"), [ROWS_AT + COLUMNS + 2]);
        assert_eq!(
            paper_matches("map"),
            [TITLE_AT, INTRODUCTION_AT, ROWS_AT + COLUMNS, TASKS_AT + 1]
        );
        assert_eq!(
            paper_matches("field"),
            [ROWS_AT + 2 * COLUMNS, FIELD_TRIP_AT]
        );
        // Several blocks repeat the letter. Each is listed once.
        assert_eq!(blocks().count(), TASKS_AT + TASKS.len());
        assert!(paper_matches("e").is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn found_text_keeps_the_marks_beneath_it() {
        let mark = HighlightStyle {
            font_weight: Some(weight(Weight::Semibold)),
            background_color: Some(gpui::red()),
            ..Default::default()
        };
        let hit = HighlightStyle {
            background_color: Some(gpui::blue()),
            ..Default::default()
        };
        let both = HighlightStyle {
            background_color: hit.background_color,
            ..mark
        };
        assert_eq!(layered(&[(2..6, mark)], &[]), [(2..6, mark)]);
        assert_eq!(
            layered(&[(2..6, mark)], &[(0..1, hit), (4..8, hit)]),
            [(0..1, hit), (2..4, mark), (4..6, both), (6..8, hit)]
        );
    }

    #[test]
    fn a_match_scrolls_into_a_short_page() {
        let (mut view, shell) = crate::tests::shell();
        view.simulate_resize(size(px(1440.), px(480.)));
        view.run_until_parked();
        let show = |view: &mut VisualTestContext, index| {
            view.update(|_, cx| {
                shell.update(cx, |shell, cx| {
                    shell.show_paper_match(ROADMAP, index);
                    cx.notify();
                })
            });
            view.run_until_parked();
            view.update(|w, cx| w.draw(cx).clear(cx));
            view.update(|_, cx| {
                let paper = &shell.read(cx).views.papers[&ROADMAP];
                assert_eq!(paper.reveal.0.get(), None);
                (paper.scroll.offset().y, paper.scroll.max_offset().y)
            })
        };
        let (last, max) = show(&mut view, TASKS_AT + 1);
        assert!(max > px(0.));
        assert_eq!(last, -max);
        // A block already in view doesn't move the page.
        assert_eq!(show(&mut view, TASKS_AT).0, last);
        assert!(show(&mut view, TITLE_AT).0 > last);
    }
}
