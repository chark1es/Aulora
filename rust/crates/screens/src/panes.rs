//! What is open in every workspace. Someone who goes to another one, or gets there by a
//! notice, finds the first as they left it.
//!
//! Android asks before it goes back, which is [`Panes::back`]. UIKit has the same stacks as
//! controllers, and while someone swipes back, only UIKit knows whether they will finish. So
//! it says how deep a stack is afterwards, and [`Panes::settle`] follows.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `W` names a workspace, and `P` is something that can be open in it, on top of its first
/// screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panes<W, P> {
    /// The workspace that is shown.
    here: Option<W>,
    /// What is open in each, from the bottom up. Pairs, because a key can be more than text.
    open: Vec<(W, Vec<P>)>,
}

impl<W, P> Default for Panes<W, P> {
    fn default() -> Self {
        Self {
            here: None,
            open: Vec::new(),
        }
    }
}

/// More than anyone opens on top of each other. A saved file can't ask for more.
const DEEPEST: usize = 20;

impl<W: Clone + Ord, P: PartialEq> Panes<W, P> {
    pub fn here(&self) -> Option<&W> {
        self.here.as_ref()
    }

    pub fn go(&mut self, workspace: Option<W>) {
        self.here = workspace;
    }

    /// From the bottom up. The first screen isn't among them.
    pub fn open(&self, workspace: &W) -> &[P] {
        let found = self.open.iter().find(|(own, _)| own == workspace);
        found.map_or(&[], |(_, panes)| panes)
    }

    /// Opens something in a workspace, and goes there. False if that is on top already, as
    /// after two quick taps.
    pub fn push(&mut self, workspace: W, pane: P) -> bool {
        self.here = Some(workspace.clone());
        self.add(workspace, pane)
    }

    /// The same without going there.
    pub fn add(&mut self, workspace: W, pane: P) -> bool {
        let at = match self.open.iter().position(|(own, _)| *own == workspace) {
            Some(at) => at,
            None => {
                self.open.push((workspace, Vec::new()));
                self.open.len() - 1
            }
        };
        let panes = &mut self.open[at].1;
        if panes.last() == Some(&pane) || panes.len() == DEEPEST {
            return false;
        }
        panes.push(pane);
        true
    }

    /// Everything that is open anywhere.
    pub fn all(&self) -> impl Iterator<Item = &P> {
        self.open.iter().flat_map(|(_, panes)| panes)
    }

    /// The same, each with its workspace, to correct what a file couldn't know.
    pub fn all_mut(&mut self) -> impl Iterator<Item = (&W, &mut P)> {
        let open = self.open.iter_mut();
        open.flat_map(|(own, panes)| panes.iter_mut().map(|pane| (&*own, pane)))
    }

    /// What is on top in the workspace that is shown.
    pub fn top(&self) -> Option<&P> {
        self.open(self.here.as_ref()?).last()
    }

    /// Closes what is on top, and then the workspace. False if there is nothing to close.
    pub fn back(&mut self) -> bool {
        let Some(here) = &self.here else {
            return false;
        };
        let panes = self.open.iter_mut().find(|(own, _)| own == here);
        if panes.and_then(|(_, panes)| panes.pop()).is_none() {
            self.here = None;
        }
        true
    }

    /// Closes what is on top in this workspace, whichever is shown.
    pub fn back_in(&mut self, workspace: &W) {
        if let Some((_, panes)) = self.open.iter_mut().find(|(own, _)| own == workspace) {
            panes.pop();
        }
    }

    /// Forgets the other workspaces, such as after someone signed out.
    pub fn retain(&mut self, is_there: impl Fn(&W) -> bool) {
        self.open.retain(|(own, _)| is_there(own));
        if !self.here.as_ref().is_some_and(is_there) {
            self.here = None;
        }
    }

    /// The stack of a workspace has this many screens now, with its first one. Says what
    /// was closed, the top one last. A stack never grows by itself, so more than there
    /// were means nothing.
    pub fn settle(&mut self, workspace: &W, screens: usize) -> Vec<P> {
        let left = screens.saturating_sub(1);
        match self.open.iter_mut().find(|(own, _)| own == workspace) {
            Some((_, panes)) if left < panes.len() => panes.split_off(left),
            _ => Vec::new(),
        }
    }

    /// Whether anything is open in any workspace.
    pub fn has_any(&self) -> bool {
        self.open.iter().any(|(_, panes)| !panes.is_empty())
    }

    /// Leaves out the first one that `goes`, and everything on top of it.
    pub fn cut(&mut self, goes: impl Fn(&P) -> bool) {
        for (_, panes) in &mut self.open {
            let left = panes.iter().position(&goes).unwrap_or(panes.len());
            panes.truncate(left);
        }
    }

    /// The same in one workspace. True if there was one.
    pub fn cut_in(&mut self, workspace: &W, goes: impl Fn(&P) -> bool) -> bool {
        let own = self.open.iter_mut().find(|(own, _)| own == workspace);
        let panes = own.map(|(_, panes)| panes);
        let found = panes.and_then(|panes| Some((panes.iter().position(goes)?, panes)));
        if let Some((left, panes)) = found {
            panes.truncate(left);
            return true;
        }
        false
    }

    /// The same with other names for the workspaces, and without those that have none, such
    /// as after someone signed out. A run of the app counts them, and a file needs a name
    /// that lasts.
    pub fn rename<N: Clone + Ord>(self, name: impl Fn(&W) -> Option<N>) -> Panes<N, P> {
        let mut open = BTreeMap::new();
        for (workspace, mut panes) in self.open {
            if let Some(workspace) = name(&workspace) {
                panes.truncate(DEEPEST);
                open.insert(workspace, panes);
            }
        }
        Panes {
            here: self.here.as_ref().and_then(name),
            open: open.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panes() -> Panes<u64, &'static str> {
        let mut panes = Panes::default();
        assert!(panes.push(1, "design"));
        assert!(panes.push(1, "thread"));
        assert!(panes.push(2, "account"));
        panes
    }

    #[test]
    fn every_workspace_keeps_what_is_open() {
        let mut panes = panes();
        assert_eq!(panes.here(), Some(&2));
        panes.go(Some(1));
        assert_eq!(panes.open(&1), ["design", "thread"]);
        panes.go(None);
        assert_eq!(panes.open(&2), ["account"]);
        assert!(panes.open(&3).is_empty());
        // The second of two quick taps.
        assert!(!panes.push(2, "account"));
        assert_eq!(panes.open(&2), ["account"]);
    }

    #[test]
    fn back_closes_one_after_the_other_and_then_the_workspace() {
        let mut panes = panes();
        panes.go(Some(1));
        assert_eq!(panes.top(), Some(&"thread"));
        assert!(panes.back());
        assert_eq!(panes.top(), Some(&"design"));
        assert!(panes.back() && panes.top().is_none() && panes.here() == Some(&1));
        assert!(panes.back() && panes.here().is_none());
        assert!(!panes.back());
        assert_eq!(panes.open(&2), ["account"]);
    }

    #[test]
    fn nothing_is_left_of_who_signed_out() {
        let mut panes = panes();
        panes.retain(|own| *own != 2);
        assert_eq!((panes.here(), panes.top()), (None, None));
        assert!(panes.open(&2).is_empty());
        assert_eq!(panes.open(&1), ["design", "thread"]);
    }

    #[test]
    fn the_stack_on_the_phone_decides_what_was_closed() {
        let mut panes = panes();
        // A swipe that was let go halfway, and one that wasn't.
        assert!(panes.settle(&1, 3).is_empty());
        assert_eq!(panes.settle(&1, 2), ["thread"]);
        assert_eq!(panes.open(&1), ["design"]);
        // Held on the back button, all the way.
        assert!(panes.push(1, "thread"));
        assert_eq!(panes.settle(&1, 1), ["design", "thread"]);
        assert!(panes.open(&1).is_empty());
        // It can't open anything, and a stack without a screen is one that goes.
        assert!(panes.settle(&1, 9).is_empty());
        assert_eq!(panes.settle(&2, 0), ["account"]);
        assert!(panes.settle(&7, 1).is_empty());
    }

    #[test]
    fn a_part_of_one_workspace_goes_with_all_that_lies_on_it() {
        let mut panes = panes();
        panes.push(2, "design");
        assert!(panes.cut_in(&1, |pane| *pane == "design"));
        assert!(panes.open(&1).is_empty());
        assert_eq!(panes.open(&2), ["account", "design"]);
        assert!(!panes.cut_in(&2, |pane| *pane == "thread"));
        assert!(!panes.cut_in(&7, |_| true));
    }

    #[test]
    fn it_comes_back_from_a_file_without_those_who_signed_out() {
        let name = |number: &u64| (*number != 1).then(|| format!("workspace {number}"));
        let mut open = Panes::default();
        for (workspace, pane) in [(1_u64, "design".to_owned()), (2, "general".to_owned())] {
            open.push(workspace, pane);
        }
        let text = serde_json::to_string(&open.clone().rename(name)).unwrap();
        assert!(!text.contains("design"));
        let read: Panes<String, String> = serde_json::from_str(&text).unwrap();
        // The next run counts anew.
        let next = read.rename(|name| (name == "workspace 2").then_some(8_u64));
        assert_eq!(next.here(), Some(&8));
        assert_eq!(next.open(&8), ["general"]);
        // Whoever was shown has gone.
        open.go(Some(1));
        assert_eq!(open.rename(name).here(), None);
    }

    #[test]
    fn a_file_can_not_ask_for_a_thousand_screens() {
        let deep = Panes {
            here: Some(1),
            open: vec![(1, (0..1000).collect::<Vec<i32>>())],
        };
        let mut panes = deep.rename(|own| Some(*own));
        assert_eq!(panes.open(&1).len(), DEEPEST);
        assert!(!panes.push(1, 5000));
    }
}
