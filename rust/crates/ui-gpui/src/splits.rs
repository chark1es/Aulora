//! Horizontal GPUI projection of the four-leaf workspace. A split can be
//! at most two branches below the root, so paths need no heap storage.
use super::*;
use Branch::{First, Second};
use aulora_workspace::{Branch, MAX_LEAVES};
const PATHS: [&[Branch]; 7] = [
    &[],
    &[First],
    &[Second],
    &[First, First],
    &[First, Second],
    &[Second, First],
    &[Second, Second],
];
#[derive(Clone, Copy)]
pub(super) struct Split {
    pub index: usize,
    pub x: f32,
    pub width: f32,
    pub left: f32,
    pub min: f32,
    pub max: f32,
}
impl Split {
    pub fn resize(self, workspace: &mut Workspace, offset: f32) {
        workspace.resize_at(PATHS[self.index], offset, self.width);
    }
}
#[derive(Clone, Copy)]
pub(super) struct Columns {
    pub panes: [(Pane, f32); MAX_LEAVES],
    pub count: usize,
    pub splits: [Option<Split>; 7],
}
impl Columns {
    fn add(&mut self, node: &Node, index: usize, x: f32, width: f32) {
        match node {
            Node::Leaf(leaf) => {
                self.panes[self.count] = (leaf.id, width);
                self.count += 1
            }
            Node::Split { first, second, .. } => {
                let left = node.divider(width).unwrap();
                let min = first.minimum(Axis::Horizontal).min(left);
                let max = (width - second.minimum(Axis::Horizontal)).max(left);
                self.splits[index] = Some(Split {
                    index,
                    x,
                    width,
                    left,
                    min,
                    max,
                });
                self.add(first, 2 * index + 1, x, left);
                self.add(second, 2 * index + 2, x + left, width - left);
            }
        }
    }
    pub fn collapsed(&self, width: f32) -> bool {
        width < self.count as f32 * t::space(80)
    }
    pub fn iter(&self) -> impl Iterator<Item = (Pane, f32)> + '_ {
        self.panes[..self.count].iter().copied()
    }
    pub fn adjacent(&self, p: Pane, back: bool, wrap: bool) -> Pane {
        let i = self.iter().position(|(id, _)| p == id).unwrap();
        let n = self.count;
        if !wrap && (back && i == 0 || !back && i + 1 == n) {
            return p;
        }
        self.panes[(i + if back { n - 1 } else { 1 }) % n].0
    }
}
impl Shell {
    pub(super) fn columns(&self, width: f32) -> Columns {
        let mut layout = Columns {
            panes: [(CHAT, 0.); MAX_LEAVES],
            count: 0,
            splits: [None; 7],
        };
        let root = self.workspace.root();
        layout.add(root, 0, 0., width);
        // The untouched servers-on composition gives Drive 560 of 1320 px.
        // Never write this display constraint into the server’s saved ratio.
        if self.server_list
            && layout.count == 2
            && let Node::Split { ratio, .. } = root
            && *ratio == INITIAL_RATIO
            && let Some(split) = &mut layout.splits[0]
        {
            split.left = (width * (760. / 1320.)).round().clamp(split.min, split.max);
            layout.panes[0].1 = split.left;
            layout.panes[1].1 = width - split.left;
        }
        layout
    }
    pub(super) fn split_handle(&self, i: usize) -> &FocusHandle {
        if i == 0 {
            &self.divider
        } else {
            &self.nested[i - 1]
        }
    }
    pub(super) fn split_key(&mut self, key: &str, w: &Window, cx: &mut Context<Self>) -> bool {
        if !matches!(key, "home" | "end" | "left" | "right") {
            return false;
        }
        let splits = self.columns(self.width(w)).splits;
        let Some(split) = splits
            .into_iter()
            .flatten()
            .find(|d| self.split_handle(d.index).is_focused(w))
        else {
            return false;
        };
        let next = match key {
            "home" => split.min,
            "end" => split.max,
            "left" => split.left - 16.,
            _ => split.left + 16.,
        };
        split.resize(&mut self.workspace, next);
        cx.notify();
        true
    }
    pub(super) fn split_tab(
        &mut self,
        tab: Tab,
        to: Pane,
        before: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.workspace.root();
        let Some(from) = root.owner(tab) else { return };
        if from == to && root.leaf(from).unwrap().tabs().len() == 1 {
            return;
        }
        let Some(id) = (0..MAX_LEAVES as u64)
            .map(Pane)
            .find(|p| root.leaf(*p).is_none())
        else {
            return;
        };
        self.workspace.close(tab);
        self.workspace
            .split_leaf(to, id, tab, Axis::Horizontal, self.saved_ratio, before);
        self.memory.remove(&from);
        self.command(Command::SelectTab(tab), w, cx);
    }
    pub(super) fn drop_zone(&self, p: Pane, before: bool, cx: &Context<Self>) -> Control {
        div()
            .id(("edge", usize::from(before)))
            .absolute()
            .top(s(10))
            .bottom_0()
            .w(s(10))
            .when(before, |x| x.left_0())
            .when(!before, |x| x.right_0())
            .drag_over::<Tab>(|x, _, _, _| {
                x.bg(c(t::ACCENT_SOFT))
                    .border_2()
                    .border_color(c(t::ACCENT))
            })
            .on_drop(
                cx.listener(move |this, tab: &Tab, w, cx| this.split_tab(*tab, p, before, w, cx)),
            )
    }
}
