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
    pub fn from_snapshot(source: &str, mut tab: impl FnMut(&str) -> Option<TabId>) -> Option<Self> {
        let mut reader = Reader {
            words: source.split_whitespace(),
            panes: [false; MAX_LEAVES],
            tabs: HashSet::new(),
        };
        let focused = LeafId(reader.words.next()?.parse().ok()?);
        let root = reader.node(0, &mut tab)?;
        if reader.words.next().is_some() || root.leaf(focused).is_none() {
            return None;
        }
        Some(Self { root, focused })
    }
}

struct Reader<'a> {
    words: SplitWhitespace<'a>,
    panes: [bool; MAX_LEAVES],
    tabs: HashSet<TabId>,
}

impl Reader<'_> {
    fn node(&mut self, depth: usize, tab: &mut impl FnMut(&str) -> Option<TabId>) -> Option<Node> {
        match self.words.next()? {
            "S" if depth + 1 < MAX_LEAVES => {
                let ratio = self.words.next()?.parse::<f32>().ok()?;
                if !(0.0..=1.0).contains(&ratio) {
                    return None;
                }
                Some(Node::Split {
                    axis: Axis::Horizontal,
                    ratio,
                    first: Box::new(self.node(depth + 1, tab)?),
                    second: Box::new(self.node(depth + 1, tab)?),
                })
            }
            "L" => {
                let id: usize = self.words.next()?.parse().ok()?;
                if std::mem::replace(self.panes.get_mut(id)?, true) {
                    return None;
                }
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
                Some(Node::Leaf(Leaf {
                    id: LeafId(id as u64),
                    active: tabs[selected],
                    tabs,
                }))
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
            "0 S 0.5 L 0 0 1 1 L 4 0 1 2",
            "0 S 0.5 S 0.5 S 0.5 S 0.5",
        ] {
            assert!(
                Workspace::from_snapshot(bad, |s| s.parse().ok().map(TabId)).is_none(),
                "{bad}"
            );
        }
    }
}
