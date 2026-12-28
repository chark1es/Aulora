//! One horizontal pane tree, in preorder. Callers version the enclosing
//! file and encode each tab as one whitespace-free token. Focus is a leaf
//! ID, while selection within a leaf is an index, so tab IDs can change.
use super::*;
use std::collections::HashSet;
use std::fmt::Write;
use std::str::SplitWhitespace;

impl Workspace {
    pub fn snapshot(&self, tab: impl FnMut(TabId) -> String) -> Option<String> {
        self.snapshot_of(|_| true, tab)
    }

    /// Leaves out the tabs that `keep` refuses. The active tab of each leaf
    /// always stays, so the panes stay as they are.
    pub fn snapshot_of(
        &self,
        keep: impl Fn(TabId) -> bool,
        mut tab: impl FnMut(TabId) -> String,
    ) -> Option<String> {
        fn write_node(
            node: &Node,
            out: &mut String,
            keep: &impl Fn(TabId) -> bool,
            tab: &mut impl FnMut(TabId) -> String,
        ) -> Option<()> {
            match node {
                Node::Leaf(leaf) => {
                    let kept = |id: &TabId| *id == leaf.active || keep(*id);
                    let tabs: Vec<_> = leaf.tabs.iter().copied().filter(kept).collect();
                    let active = tabs.iter().position(|id| *id == leaf.active)?;
                    write!(out, " L {} {active} {}", leaf.id.0, tabs.len()).ok()?;
                    for id in tabs {
                        let token = tab(id);
                        if token.is_empty() || token.contains(char::is_whitespace) {
                            return None;
                        }
                        out.push(' ');
                        out.push_str(&token);
                    }
                }
                Node::Split {
                    axis: Axis::Horizontal,
                    ratio,
                    first,
                    second,
                } => {
                    write!(out, " S {ratio}").ok()?;
                    write_node(first, out, keep, tab)?;
                    write_node(second, out, keep, tab)?;
                }
                Node::Split {
                    axis: Axis::Vertical,
                    ..
                } => return None,
            }
            Some(())
        }
        let mut out = self.focused.0.to_string();
        write_node(&self.root, &mut out, &keep, &mut tab)?;
        Some(out)
    }

    /// The callback assigns fresh IDs. Stage any external work until the
    /// complete tree has been accepted, including its final focus target.
    ///
    /// Another version may have had more panes. The tabs of those beyond the
    /// limit join the last one that fits, with focus if they had it.
    pub fn from_snapshot(source: &str, mut tab: impl FnMut(&str) -> Option<TabId>) -> Option<Self> {
        let mut words = source.split_whitespace();
        let focused = words.next()?.parse().ok()?;
        let mut reader = Reader {
            words,
            focused,
            splits: 0,
            ids: Vec::new(),
            tabs: HashSet::new(),
            spare: Vec::new(),
            moved: None,
        };
        let mut root = reader.node(&mut tab)??;
        if reader.words.next().is_some() || !reader.ids.contains(&focused) {
            return None;
        }
        // IDs double as the names of the panes, so they stay within the limit.
        let kept = &reader.ids[..reader.ids.len().min(MAX_LEAVES)];
        let mut free = (0..MAX_LEAVES as u64).filter(|id| !kept.contains(id));
        let mut last = LeafId(0);
        let mut focus = None;
        root.each(&mut |leaf| {
            if leaf.id.0 == focused {
                focus = Some(leaf.active);
            }
            if leaf.id.0 >= MAX_LEAVES as u64
                && let Some(id) = free.next()
            {
                leaf.id = LeafId(id);
            }
            last = leaf.id;
        });
        let end = root.leaf_mut(last)?;
        end.tabs.extend(reader.spare);
        if let Some(active) = reader.moved {
            end.active = active;
        }
        let focused = root.owner(focus.or(reader.moved)?)?;
        Some(Self { root, focused })
    }
}

/// More panes than any version has had. This only bounds a damaged file.
const MOST: usize = 32;

struct Reader<'a> {
    words: SplitWhitespace<'a>,
    focused: u64,
    /// Also bounds how deep the tree goes.
    splits: usize,
    /// Every leaf in the file, from left to right.
    ids: Vec<u64>,
    tabs: HashSet<TabId>,
    /// Tabs of the leaves that don't fit.
    spare: Vec<TabId>,
    /// The active tab of the focused leaf, if that is one of them.
    moved: Option<TabId>,
}

impl Reader<'_> {
    /// `Some(None)` for a part of the tree with nothing left in it.
    fn node(&mut self, tab: &mut impl FnMut(&str) -> Option<TabId>) -> Option<Option<Node>> {
        match self.words.next()? {
            "S" => {
                let ratio = self.words.next()?.parse::<f32>().ok()?;
                self.splits += 1;
                if !(0.0..=1.0).contains(&ratio) || self.splits >= MOST {
                    return None;
                }
                let (first, second) = (self.node(tab)?, self.node(tab)?);
                Some(match (first, second) {
                    (Some(first), Some(second)) => Some(Node::Split {
                        axis: Axis::Horizontal,
                        ratio,
                        first: Box::new(first),
                        second: Box::new(second),
                    }),
                    (one, None) | (None, one) => one,
                })
            }
            "L" => {
                let id: u64 = self.words.next()?.parse().ok()?;
                if self.ids.contains(&id) || self.ids.len() == MOST {
                    return None;
                }
                let fits = self.ids.len() < MAX_LEAVES;
                self.ids.push(id);
                let selected: usize = self.words.next()?.parse().ok()?;
                let count: usize = self.words.next()?.parse().ok()?;
                if selected >= count {
                    return None;
                }
                // Never reserve from an unchecked count in a file.
                let mut tabs = Vec::new();
                for _ in 0..count {
                    let view = tab(self.words.next()?)?;
                    if !self.tabs.insert(view) {
                        return None;
                    }
                    tabs.push(view);
                }
                let active = tabs[selected];
                if !fits {
                    if id == self.focused {
                        self.moved = Some(active);
                    }
                    self.spare.extend(tabs);
                    return Some(None);
                }
                Some(Some(Node::Leaf(Leaf {
                    id: LeafId(id),
                    active,
                    tabs,
                })))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_panes_keep_order_focus_selection_and_ratios_with_new_tab_ids() {
        let mut w = Workspace::new(LeafId(0), TabId(8));
        w.activate(LeafId(0), TabId(17));
        w.activate(LeafId(0), TabId(8));
        for n in 1..=3 {
            assert!(w.split_leaf(LeafId(0), LeafId(n), TabId(n), Axis::Horizontal, 0.3, true));
        }
        w.focus(LeafId(0));
        let encoded = w.snapshot(|id| id.0.to_string()).unwrap();
        let restored =
            Workspace::from_snapshot(&encoded, |s| Some(TabId(s.parse::<u64>().ok()? + 20)))
                .unwrap();
        assert_eq!(restored.current().tabs(), [TabId(28), TabId(37)]);
        assert_eq!(restored.current().active(), TabId(28));
        assert_eq!(
            restored.snapshot(|id| (id.0 - 20).to_string()).unwrap(),
            encoded
        );
        let ids = |w: &Workspace| -> Vec<Vec<TabId>> {
            let leaves = w.root().leaves();
            leaves.iter().map(|leaf| leaf.tabs().to_vec()).collect()
        };
        assert_eq!(ids(&w).len(), 4);
        // Every pane keeps its active tab, whatever else is left out.
        let least = w.snapshot_of(|_| false, |id| id.0.to_string()).unwrap();
        let least = Workspace::from_snapshot(&least, |s| s.parse().ok().map(TabId)).unwrap();
        let active: Vec<_> = w
            .root()
            .leaves()
            .iter()
            .map(|it| vec![it.active()])
            .collect();
        assert_eq!(ids(&least), active);
        assert_eq!(least.focused(), w.focused());
    }

    #[test]
    fn panes_beyond_the_limit_join_the_last_one() {
        let read = |source: &str| {
            let w = Workspace::from_snapshot(source, |s| s.parse().ok().map(TabId)).unwrap();
            let panes: Vec<_> = w
                .root()
                .leaves()
                .iter()
                .map(|leaf| {
                    (
                        leaf.id.0,
                        leaf.tabs().iter().map(|it| it.0).collect::<Vec<_>>(),
                    )
                })
                .collect();
            // It is a tree like any other from here on.
            let saved = w.snapshot(|id| id.0.to_string()).unwrap();
            let again = Workspace::from_snapshot(&saved, |s| s.parse().ok().map(TabId));
            assert_eq!(again.unwrap().root(), w.root());
            (panes, w.focused().0, w.current().active().0)
        };
        let five =
            "S 0.5 S 0.5 L 0 0 1 10 L 1 1 2 11 12 S 0.5 S 0.5 L 4 0 1 13 L 2 0 1 14 L 3 0 2 15 16";
        let panes = vec![
            (0, vec![10]),
            (1, vec![11, 12]),
            // An ID beyond the limit gets one that is free.
            (3, vec![13]),
            (2, vec![14, 15, 16]),
        ];
        assert_eq!(read(&format!("1 {five}")), (panes.clone(), 1, 12));
        assert_eq!(read(&format!("4 {five}")), (panes.clone(), 3, 13));
        // Focus goes along with the tab that had it.
        assert_eq!(read(&format!("3 {five}")), (panes, 2, 15));
    }

    #[test]
    fn malformed_or_ambiguous_panes_are_rejected() {
        for bad in [
            "1 L 0 0 1 7",
            "0 L 0 1 1 7",
            "0 L 0 0 0",
            "0 L 0 0 2 7",
            "0 L 0 0 1 7 extra",
            "0 S NaN L 0 0 1 1 L 1 0 1 2",
            "0 S 0.5 L 0 0 1 1 L 0 0 1 2",
            "0 L 0 0 2 7 7",
            "0 S 0.5 S 0.5 S 0.5 S 0.5",
        ] {
            assert!(
                Workspace::from_snapshot(bad, |s| s.parse().ok().map(TabId)).is_none(),
                "{bad}"
            );
        }
    }
}
