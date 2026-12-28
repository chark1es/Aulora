//! Stable view IDs are independent of document IDs. Two views of the same
//! document have distinct TabIds and can live in different leaves.
pub mod commands;
mod route;
mod snapshot;
pub use route::{Invalid, Link, MAX_LINK, Restore, Route, SCHEME, valid_id};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LeafId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}
#[derive(Debug, PartialEq)]
pub struct Leaf {
    pub id: LeafId,
    tabs: Vec<TabId>,
    active: TabId,
}
impl Leaf {
    fn new(id: LeafId, tab: TabId) -> Self {
        Self {
            id,
            tabs: vec![tab],
            active: tab,
        }
    }
    pub fn active(&self) -> TabId {
        self.active
    }
    pub fn tabs(&self) -> &[TabId] {
        &self.tabs
    }
}
#[derive(Debug, PartialEq)]
pub enum Node {
    Leaf(Leaf),
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}
#[derive(Clone, Copy, Debug)]
pub enum Branch {
    First,
    Second,
}

impl Node {
    pub fn minimum(&self, along: Axis) -> f32 {
        match self {
            Self::Leaf(_) => MIN_PANE,
            Self::Split {
                axis,
                first,
                second,
                ..
            } => {
                let a = first.minimum(along);
                let b = second.minimum(along);
                if *axis == along { a + b } else { a.max(b) }
            }
        }
    }

    /// Divider offset in local coordinates. Extent is the width for a
    /// horizontal split, or the height for a vertical one.
    pub fn divider(&self, extent: f32) -> Option<f32> {
        let Self::Split {
            axis,
            ratio,
            first,
            second,
        } = self
        else {
            return None;
        };
        let a = first.minimum(*axis);
        let b = second.minimum(*axis);
        if extent < a + b {
            return Some(extent * a / (a + b));
        }
        Some((ratio * extent).round().clamp(a, extent - b))
    }

    pub fn at(&self, path: &[Branch]) -> Option<&Self> {
        path.iter().try_fold(self, |node, branch| match node {
            Self::Leaf(_) => None,
            Self::Split { first, second, .. } => Some(match branch {
                Branch::First => first.as_ref(),
                Branch::Second => second.as_ref(),
            }),
        })
    }

    pub fn leaf(&self, id: LeafId) -> Option<&Leaf> {
        match self {
            Self::Leaf(l) => (l.id == id).then_some(l),
            Self::Split { first, second, .. } => first.leaf(id).or_else(|| second.leaf(id)),
        }
    }
    /// Every leaf, from left to right.
    pub fn leaves(&self) -> Vec<&Leaf> {
        match self {
            Self::Leaf(leaf) => vec![leaf],
            Self::Split { first, second, .. } => {
                let mut all = first.leaves();
                all.extend(second.leaves());
                all
            }
        }
    }
    /// Visits every leaf, from left to right.
    fn each(&mut self, visit: &mut impl FnMut(&mut Leaf)) {
        match self {
            Self::Leaf(leaf) => visit(leaf),
            Self::Split { first, second, .. } => {
                first.each(visit);
                second.each(visit);
            }
        }
    }
    fn slot(&mut self, id: LeafId) -> Option<&mut Node> {
        match self {
            Self::Leaf(l) if l.id != id => None,
            Self::Leaf(_) => Some(self),
            Self::Split { first, second, .. } => first.slot(id).or_else(|| second.slot(id)),
        }
    }
    fn leaf_mut(&mut self, id: LeafId) -> Option<&mut Leaf> {
        match self.slot(id)? {
            Self::Leaf(l) => Some(l),
            _ => unreachable!(),
        }
    }
    pub fn owner(&self, tab: TabId) -> Option<LeafId> {
        match self {
            Self::Leaf(l) => l.tabs.contains(&tab).then_some(l.id),
            Self::Split { first, second, .. } => first.owner(tab).or_else(|| second.owner(tab)),
        }
    }
    fn first_id(&self) -> LeafId {
        match self {
            Self::Leaf(l) => l.id,
            Self::Split { first, .. } => first.first_id(),
        }
    }
    fn last_id(&self) -> LeafId {
        match self {
            Self::Leaf(l) => l.id,
            Self::Split { second, .. } => second.last_id(),
        }
    }
    fn count(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split { first, second, .. } => first.count() + second.count(),
        }
    }
    // Return the nearest surviving leaf. None means this subtree is empty.
    fn remove(&mut self, id: LeafId, tab: TabId) -> Result<Option<LeafId>, ()> {
        match self {
            Self::Leaf(l) => {
                if l.id != id {
                    return Err(());
                }
                let i = l.tabs.iter().position(|t| *t == tab).ok_or(())?;
                l.tabs.remove(i);
                if l.tabs.is_empty() {
                    return Ok(None);
                }
                if l.active == tab {
                    l.active = l.tabs[i.min(l.tabs.len() - 1)]
                }
                Ok(Some(id))
            }
            Self::Split { first, second, .. } => {
                // The sibling's leaf beside the shared divider is nearest.
                let (branch, sibling, next) = if first.leaf(id).is_some() {
                    let next = second.first_id();
                    (first, second, next)
                } else {
                    let next = first.last_id();
                    (second, first, next)
                };
                if let Some(next) = branch.remove(id, tab)? {
                    return Ok(Some(next));
                }
                // Move out the surviving sibling without cloning its tree.
                *self = std::mem::replace(sibling.as_mut(), Node::Leaf(Leaf::new(id, tab)));
                Ok(Some(next))
            }
        }
    }
}

pub const MAX_LEAVES: usize = 4;
pub const MIN_PANE: f32 = 400.;
pub struct Workspace {
    root: Node,
    focused: LeafId,
}
impl Workspace {
    pub fn new(id: LeafId, tab: TabId) -> Self {
        Self {
            root: Node::Leaf(Leaf::new(id, tab)),
            focused: id,
        }
    }
    pub fn root(&self) -> &Node {
        &self.root
    }
    pub fn focused(&self) -> LeafId {
        self.focused
    }
    pub fn current(&self) -> &Leaf {
        self.root.leaf(self.focused).unwrap()
    }
    pub fn focus(&mut self, id: LeafId) {
        if self.root.leaf(id).is_some() {
            self.focused = id;
        }
    }
    pub fn activate(&mut self, id: LeafId, tab: TabId) {
        let target = self.root.owner(tab).unwrap_or(id);
        if let Some(leaf) = self.root.leaf_mut(target) {
            if !leaf.tabs.contains(&tab) {
                leaf.tabs.push(tab);
            }
            leaf.active = tab;
            self.focused = target;
        }
    }
    pub fn split_leaf(
        &mut self,
        at: LeafId,
        new: LeafId,
        tab: TabId,
        axis: Axis,
        ratio: f32,
        before: bool,
    ) -> bool {
        if self.root.count() >= MAX_LEAVES
            || self.root.leaf(new).is_some()
            || self.root.owner(tab).is_some()
            || !ratio.is_finite()
            || !(0.0..=1.0).contains(&ratio)
        {
            return false;
        }
        let Some(slot) = self.root.slot(at) else {
            return false;
        };
        let mut first = Box::new(std::mem::replace(slot, Node::Leaf(Leaf::new(new, tab))));
        let mut second = Box::new(Node::Leaf(Leaf::new(new, tab)));
        if before {
            std::mem::swap(&mut first, &mut second);
        }
        *slot = Node::Split {
            axis,
            ratio,
            first,
            second,
        };
        self.focused = new;
        true
    }
    pub fn split(&self, extent: f32) -> Option<f32> {
        self.root.divider(extent)
    }
    pub fn resize(&mut self, offset: f32, extent: f32) {
        self.resize_at(&[], offset, extent);
    }
    /// Path from root, and offset and extent local to the addressed split.
    /// Preserve the preferred ratio when pinned at minimum size.
    pub fn resize_at(&mut self, path: &[Branch], offset: f32, extent: f32) -> bool {
        let mut node = &mut self.root;
        for branch in path {
            let Node::Split { first, second, .. } = node else {
                return false;
            };
            node = match branch {
                Branch::First => first,
                Branch::Second => second,
            };
        }
        let Node::Split {
            axis,
            ratio,
            first,
            second,
        } = node
        else {
            return false;
        };
        if !extent.is_finite()
            || !offset.is_finite()
            || extent <= first.minimum(*axis) + second.minimum(*axis)
        {
            return false;
        }
        *ratio = offset.clamp(first.minimum(*axis), extent - second.minimum(*axis)) / extent;
        true
    }
    /// False only for a missing tab or the last window tab.
    pub fn close(&mut self, tab: TabId) -> bool {
        let Some(id) = self.root.owner(tab) else {
            return false;
        };
        if matches!(&self.root,Node::Leaf(l) if l.tabs.len()==1) {
            return false;
        }
        self.focused = self
            .root
            .remove(id, tab)
            .expect("known owner")
            .expect("surviving leaf");
        true
    }
    /// Boundary 0 precedes the first tab, n follows the last. Boundaries
    /// refer to the destination before the source is removed.
    pub fn move_tab(&mut self, tab: TabId, to: LeafId, boundary: usize) {
        let Some(from) = self.root.owner(tab) else {
            return;
        };
        if self.root.leaf(to).is_none() {
            return;
        }
        if from == to {
            let leaf = self.root.leaf_mut(to).unwrap();
            let i = leaf.tabs.iter().position(|t| *t == tab).unwrap();
            leaf.tabs.remove(i);
            let at = boundary - usize::from(i < boundary);
            leaf.tabs.insert(at.min(leaf.tabs.len()), tab);
        } else {
            self.close(tab);
            let leaf = self.root.leaf_mut(to).unwrap();
            leaf.tabs.insert(boundary.min(leaf.tabs.len()), tab);
            leaf.active = tab;
        }
        self.focused = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: LeafId = LeafId(0);
    const B: LeafId = LeafId(1);
    #[test]
    fn recursive_extents_and_local_resize() {
        let mut w = Workspace::new(A, TabId(0));
        assert!(w.split_leaf(A, B, TabId(1), Axis::Horizontal, 0.5, false));
        let c = LeafId(2);
        assert!(w.split_leaf(B, c, TabId(2), Axis::Horizontal, 0.5, false));
        assert_eq!(w.root.minimum(Axis::Horizontal), 3. * MIN_PANE);
        assert_eq!(w.root.minimum(Axis::Vertical), MIN_PANE);
        assert_eq!(w.split(1300.), Some(500.));
        let path = [Branch::Second];
        assert!(w.resize_at(&path, 600., 1100.));
        assert_eq!(w.root.at(&path).unwrap().divider(1100.), Some(600.));
        assert_eq!(w.split(2400.), Some(1200.));
        assert!(w.split_leaf(c, LeafId(3), TabId(3), Axis::Vertical, 0.5, false));
        assert_eq!(w.root.minimum(Axis::Horizontal), 3. * MIN_PANE);
        assert_eq!(w.root.minimum(Axis::Vertical), 2. * MIN_PANE);
        let path = [Branch::Second, Branch::Second];
        assert!(w.resize_at(&path, 440., 1000.));
        assert_eq!(w.root.at(&path).unwrap().divider(1000.), Some(440.));
        assert!(w.root.remove(c, TabId(1)).is_err());
        assert!(w.root.remove(LeafId(99), TabId(3)).is_err());
        assert_eq!(w.root.count(), 4);
        assert_eq!(w.root.owner(TabId(2)), Some(c));
    }
    #[test]
    fn insertion_boundaries() {
        let mut w = Workspace::new(A, TabId(1));
        for i in 2..=4 {
            w.activate(A, TabId(i));
        }
        for (boundary, expected) in [
            (3, [2, 3, 1, 4]),
            (1, [2, 1, 3, 4]),
            (2, [2, 1, 3, 4]),
            (4, [2, 3, 4, 1]),
            (0, [1, 2, 3, 4]),
        ] {
            w.move_tab(TabId(1), A, boundary);
            assert_eq!(w.current().tabs(), expected.map(TabId));
            assert_eq!(w.current().active(), TabId(4));
        }
    }
    #[test]
    fn nested_moves_and_collapse() {
        let mut w = Workspace::new(A, TabId(0));
        for i in 1..=4 {
            assert_eq!(
                w.split_leaf(
                    LeafId(i - 1),
                    LeafId(i),
                    TabId(i),
                    Axis::Vertical,
                    0.6,
                    false
                ),
                i < 4
            );
        }
        assert_eq!(w.root.count(), 4);
        w.move_tab(TabId(2), B, 0);
        assert_eq!(w.current().tabs(), [TabId(2), TabId(1)]);
        assert_eq!(w.current().active(), TabId(2));
        assert!(w.root.leaf(LeafId(2)).is_none());
        assert!(w.close(TabId(2)));
        assert_eq!(w.current().active(), TabId(1));
        assert!(w.close(TabId(1)));
        assert_eq!(w.focused(), LeafId(3));
        w.move_tab(TabId(3), A, 1);
        assert_eq!(w.root.count(), 1);
        assert!(w.close(TabId(3)));
        assert!(!w.close(TabId(0)));
        assert_eq!(w.current().tabs(), [TabId(0)]);
    }
    /// Every way to reach four panes: any pane, split on either side.
    #[test]
    fn split_orders_survive_snapshots_closes_and_moves() {
        fn tabs(node: &Node, out: &mut Vec<u64>) {
            match node {
                Node::Leaf(leaf) => out.extend(leaf.tabs.iter().map(|tab| tab.0)),
                Node::Split { first, second, .. } => {
                    tabs(first, out);
                    tabs(second, out);
                }
            }
        }
        let shown = |w: &Workspace| {
            let mut out = vec![];
            tabs(&w.root, &mut out);
            out
        };
        for choice in 0..2 * 4 * 6 {
            let mut w = Workspace::new(A, TabId(0));
            // Each pane starts with the tab of the same number.
            let mut order = vec![0];
            for (new, pick, ratio) in [
                (1, choice % 2, 0.3),
                (2, choice / 2 % 4, 0.45),
                (3, choice / 8, 0.7),
            ] {
                let (at, after) = (pick / 2, pick % 2);
                let target = LeafId(order[at]);
                let axis = Axis::Horizontal;
                assert!(w.split_leaf(target, LeafId(new), TabId(new), axis, ratio, after == 0));
                order.insert(at + after, new);
                assert_eq!(shown(&w), order);

                let saved = w.snapshot(|tab| tab.0.to_string()).unwrap();
                let load =
                    || Workspace::from_snapshot(&saved, |s| s.parse().ok().map(TabId)).unwrap();
                assert_eq!(load().root, w.root);
                assert_eq!(load().focused, w.focused);

                for (i, &id) in order.iter().enumerate() {
                    let mut rest = order.clone();
                    rest.remove(i);
                    let mut closed = load();
                    assert!(closed.close(TabId(id)));
                    assert_eq!(shown(&closed), rest);
                    let next = order.iter().position(|x| *x == closed.focused.0).unwrap();
                    assert_eq!(next.abs_diff(i), 1, "closing {id} in {saved}");

                    let to = order[(i + 1) % order.len()];
                    let mut moved = load();
                    moved.move_tab(TabId(id), LeafId(to), 1);
                    let at = rest.iter().position(|x| *x == to).unwrap();
                    rest.insert(at + 1, id);
                    assert_eq!(shown(&moved), rest);
                    assert_eq!(moved.root.count(), order.len() - 1);
                    assert_eq!(moved.focused, LeafId(to));
                    assert_eq!(moved.current().tabs(), [TabId(to), TabId(id)]);
                    assert_eq!(moved.current().active(), TabId(id));
                }
            }
        }
    }
    #[test]
    fn independent_views_and_minimum() {
        let views = [(TabId(0), "map"), (TabId(1), "map")];
        let mut w = Workspace::new(A, views[0].0);
        assert!(!w.split_leaf(A, B, views[0].0, Axis::Horizontal, 0.5, false));
        assert!(w.split_leaf(A, B, views[1].0, Axis::Horizontal, 0.5, false));
        assert!(!w.split_leaf(A, B, TabId(2), Axis::Horizontal, 0.5, false));
        w.activate(B, TabId(2));
        assert_eq!(w.root.leaf(A).unwrap().active(), views[0].0);
        w.resize(720., 1200.);
        assert_eq!(w.split(900.), Some(500.));
        assert_eq!(w.split(600.), Some(300.));
        w.resize(0., 600.);
        assert_eq!(w.split(1200.), Some(720.));
    }
}
