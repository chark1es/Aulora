use super::*;
use aulora_workspace::Axis;
pub const CHAT: Pane = Pane(0);
pub const DRIVE: Pane = Pane(1);
pub const DESIGN: Tab = Tab(0);
pub const BOARD: Tab = Tab(1);
pub const GENERAL: Tab = Tab(2);
pub const NOTES: Tab = Tab(3);
pub const ROADMAP: Tab = Tab(4);
pub const GUIDE: Tab = Tab(5);
pub const INITIAL_RATIO: f32 = 584. / 1144.;
pub trait Destination {
    fn pane(self) -> Pane;
}
impl Destination for Tab {
    fn pane(self) -> Pane {
        if matches!(self, ROADMAP | GUIDE) {
            DRIVE
        } else {
            CHAT
        }
    }
}
pub fn workspace() -> Workspace {
    let mut w = Workspace::new(CHAT, DESIGN);
    for tab in [BOARD, GENERAL, NOTES, DESIGN] {
        w.activate(CHAT, tab);
    }
    w.split_leaf(CHAT, DRIVE, ROADMAP, Axis::Horizontal, INITIAL_RATIO, false);
    w.activate(DRIVE, GUIDE);
    w.activate(DRIVE, ROADMAP);
    w.focus(CHAT);
    w
}
#[derive(Clone, Copy)]
pub enum Command {
    Focus(Pane),
    Activate(Tab),
    SelectTab(Tab),
    Close(Tab),
    Move(Tab, usize),
}
