use super::*;
pub const CHAT: Pane = Pane(0);
pub const DRIVE: Pane = Pane(1);
pub const DESIGN: Tab = Tab(0);
pub const BOARD: Tab = Tab(1);
pub const THEO: Tab = Tab(2);
pub const NOTES: Tab = Tab(3);
pub const ROADMAP: Tab = Tab(4);
pub const GUIDE: Tab = Tab(5);
pub const GENERAL: Tab = Tab(6);
pub const MEETINGS: Tab = Tab(7);
pub const GITHUB: Tab = Tab(8);
pub const CALENDAR: Tab = Tab(9);
pub const INBOX: Tab = Tab(10);
pub const FEATURES: [Tab; 7] = [DESIGN, MEETINGS, BOARD, NOTES, GITHUB, CALENDAR, ROADMAP];
pub const SERVERS: [(&str, &str); 4] = [
    ("RS", "Ridgeline Studio"),
    ("NB", "North Bay"),
    ("OT", "Open Trail"),
    ("FW", "Fieldwork"),
];
// The frozen frame reserves 568 px for Drive at the reference width.
pub const INITIAL_RATIO: f32 = 808. / 1376.;
pub fn conversation(route: Tab) -> Option<&'static aulora_chat::Conversation> {
    let title = navigation::title(route);
    aulora_chat::DIRECTORY
        .iter()
        .find(|c| c.title.trim_start_matches('#') == title)
}

/// The rail tile a route belongs to.
pub fn feature(route: Tab) -> Tab {
    if let Some(home) = features::family(route) {
        return home;
    }
    match route {
        GUIDE => ROADMAP,
        BOARD | NOTES | ROADMAP | MEETINGS | GITHUB | CALENDAR => route,
        _ => DESIGN,
    }
}
pub fn workspace() -> Workspace {
    let mut w = Workspace::new(CHAT, DESIGN);
    for tab in [BOARD, THEO, NOTES, DESIGN] {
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
    /// Close without asking the screen, which has already dealt with its work.
    Discard(Tab),
    MovedOut(Tab),
    Move(Tab, Pane, usize),
}
