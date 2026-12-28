//! The offline shell restores only known fixture destinations. Do not reuse
//! this route list for real accounts without checking access on the server.
//! Parse the entire window before creating any editors or changing focus.
use super::*;
use aulora_workspace::{Restore, Route, valid_id};
use std::{collections::HashSet, fmt::Write};

/// The most tabs a file holds, over all servers.
const MAX_TABS: usize = 64;
pub(super) const MAX_HISTORY: usize = 16;
/// How many of a tab's places are looked at for those.
const MAX_INSPECTED: usize = 256;
/// The most servers a file has a line for.
const MAX_SERVERS: usize = 64;
/// The longest layout [`Shell::snapshot`] returns, in bytes.
pub const MAX_LAYOUT: usize = 64 * 1024;

struct SavedTab {
    route: Tab,
    hidden: bool,
    back: Vec<Tab>,
    forward: Vec<Tab>,
    anchor: Option<usize>,
    /// A place in a registered feature's screen.
    place: Option<String>,
}

/// Sample destinations are numbers. A registered feature's are typed routes.
fn route(s: &str) -> Option<Tab> {
    let n = s.parse().ok()?;
    (n <= 17).then_some(Tab(n))
}

fn token(route: Tab) -> String {
    features::typed(route).map_or_else(|| route.0.to_string(), |typed| typed.to_string())
}

/// Who reads a layout.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    /// The next launch. Each route says what a restart does with it. This
    /// many steps of a tab's history go along.
    Restart(usize),
    /// Another window of this app, which takes the tab as it is.
    Window,
}

impl Reader {
    fn policy(self, route: Tab) -> Restore {
        match self {
            Self::Restart(_) => features::restart(route),
            Self::Window => Restore::Reopen,
        }
    }
    fn history(self, list: &[Tab]) -> String {
        let kept = |route: &&Tab| self.policy(**route) == Restore::Reopen;
        let depth = match self {
            Self::Restart(depth) => depth,
            Self::Window => MAX_HISTORY,
        };
        // From the end, as a tab can have been to thousands of places. All of
        // them can be ones that a restart discards, so don't look for ever.
        let near = list.iter().rev().take(MAX_INSPECTED);
        let last = near.filter(kept).take(depth);
        let mut last: Vec<_> = last.map(|it| token(*it)).collect();
        last.reverse();
        last.join(",")
    }
}

impl SavedTab {
    fn parse(token: &str) -> Option<Self> {
        let words: Vec<_> = token.split(':').collect();
        let [destination, hidden, back, forward, anchor] = words[..] else {
            return None;
        };
        let hidden = hidden.parse().ok()?;
        let Some(destination) = route(destination) else {
            return Self::parse_feature(destination.parse().ok()?, hidden, back, forward, anchor);
        };
        // An entry or a place that doesn't fit costs only itself. Earlier
        // versions wrote some for tabs that a restart discards.
        let stack = |s: &str| -> Vec<Tab> {
            s.split(',')
                .filter_map(route)
                .filter(|entry| feature(destination) == DESIGN && feature(*entry) == DESIGN)
                .take(MAX_HISTORY)
                .collect()
        };
        Some(Self {
            route: destination,
            hidden,
            back: stack(back),
            forward: stack(forward),
            anchor: anchor.parse().ok().filter(|_| destination == DESIGN),
            place: None,
        })
    }

    /// Another version may have had other features or objects. A tab this one
    /// can't open becomes the inbox, and the rest of the window still returns.
    fn parse_feature(
        saved: Route,
        hidden: bool,
        back: &str,
        forward: &str,
        anchor: &str,
    ) -> Option<Self> {
        let destination = features::resolve(&saved);
        let stack = |s: &str| -> Vec<Tab> {
            s.split(',')
                .filter_map(|entry| entry.parse::<Route>().ok())
                .filter(|entry| entry.feature() == saved.feature())
                .filter_map(|entry| features::resolve(&entry))
                .take(MAX_HISTORY)
                .collect()
        };
        Some(Self {
            route: destination.unwrap_or(INBOX),
            hidden,
            back: destination.map(|_| stack(back)).unwrap_or_default(),
            forward: destination.map(|_| stack(forward)).unwrap_or_default(),
            anchor: None,
            place: Some(anchor)
                .filter(|it| destination.is_some() && valid_id(it))
                .map(str::to_owned),
        })
    }
}

/// The platform creates the new native window asynchronously. Only remove
/// the source after the destination has accepted this exact tab.
#[derive(Clone)]
pub struct MoveToWindow {
    form: Option<transfer::Form>,
    pub layout: String,
    /// Where the tab was dropped. `None` for the display of its window.
    pub display: Option<DisplayId>,
    /// What the tab held when it asked. The source only lets go of just that.
    work: commands::Work,
    server: usize,
    tab: Tab,
    route: Tab,
}
impl EventEmitter<MoveToWindow> for Shell {}

impl Shell {
    pub fn join_desktop(&mut self, peer: Option<&Entity<Shell>>, cx: &mut Context<Self>) {
        if self.live.is_none() && self.trace.is_none() {
            let group = if let Some(peer) = peer {
                let peer = peer.read(cx);
                self.theme = peer.theme;
                self.reactions = peer.reactions.clone();
                self.profile = peer.profile.clone();
                self.call = peer.call.clone();
                self.boards = peer.boards.clone();
                self.notes = peer.notes.clone();
                self.schedules = peer.schedules.clone();
                let chat = peer.shared_chat.clone();
                self.observe_work(cx);
                // The account can have more servers than the sample.
                self.follow_profile(cx);
                chat
            } else {
                None
            };
            self.join_chat(group, cx);
        }
    }

    pub(super) fn can_move_out(&self) -> bool {
        self.shared_chat.is_some()
            && !self.move_pending
            && !self.detached
            && !matches!(self.workspace.root(), Node::Leaf(leaf) if leaf.tabs().len() == 1)
    }

    pub(super) fn move_to_window(&mut self, cx: &mut Context<Self>) {
        self.detach(self.workspace.current().active(), cx);
    }

    /// Asks for a window of its own for a tab, unless it is the only one here.
    pub(super) fn detach(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.detach_to(tab, None, cx);
    }

    pub(super) fn detach_to(
        &mut self,
        tab: Tab,
        display: Option<DisplayId>,
        cx: &mut Context<Self>,
    ) {
        if !self.can_move_out()
            || self.workspace.root().owner(tab).is_none()
            || self.composing_in(tab, cx)
        {
            return;
        }
        if self.stuck_in(tab, cx) {
            return self.announce(transfer::STUCK, cx);
        }
        let code = &self.server_info(cx).id;
        let layout = format!(
            "v1 {code} {}\n{code} {} 0 L 0 0 1 {}",
            self.server_list,
            self.saved_ratio,
            self.saved_tab(tab, Reader::Window, cx)
        );
        self.move_pending = true;
        cx.emit(MoveToWindow {
            form: self.form(tab, cx),
            layout,
            display,
            work: self.work_in(self.server, tab, cx),
            server: self.server,
            tab,
            route: self.views.routes[&tab],
        });
    }

    /// Only for a newly detached tab. A restart has no unsubmitted form.
    /// False unless this window now shows the same object with the same
    /// input, and then the source keeps its tab.
    #[must_use]
    pub fn receive_move(&mut self, request: &MoveToWindow, cx: &mut Context<Self>) -> bool {
        let tab = self.workspace.current().active();
        if self.server != request.server || self.views.routes[&tab] != request.route {
            return false;
        }
        if let Some(form) = &request.form {
            self.apply_form(tab, form, cx);
        }
        self.accepts(tab, request.route, &request.form, cx)
    }

    pub fn finish_move(
        &mut self,
        request: &MoveToWindow,
        opened: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_pending = false;
        if !opened {
            self.announce(transfer::REFUSED, cx);
        } else if self.can_move_out()
            && self.server == request.server
            && self.workspace.root().owner(request.tab).is_some()
            && self.views.routes.get(&request.tab) == Some(&request.route)
            && !self.composing_in(request.tab, cx)
            && !self.stuck_in(request.tab, cx)
            // Someone can have begun something in it meanwhile, or gone on to
            // another screen and back. Then both windows keep theirs.
            && self.work_in(self.server, request.tab, cx) == request.work
        {
            self.command(Command::MovedOut(request.tab), w, cx);
        }
    }

    fn saved_tab(&self, tab: Tab, reader: Reader, cx: &App) -> String {
        let route = self.views.routes[&tab];
        let hidden = self.views.hidden.contains(&tab);
        // Another destination has no use for this one's history and place.
        match (reader.policy(route), features::typed(route)) {
            (Restore::Home, Some(typed)) => return format!("{}:{hidden}:::", typed.feature()),
            // Every pane needs a tab, so the inbox takes its place.
            (Restore::Discard, _) => return format!("{}:{hidden}:::", INBOX.0),
            _ => {}
        }
        let (back, forward) = self
            .views
            .history
            .get(&tab)
            .map(|(b, f)| (reader.history(b), reader.history(f)))
            .unwrap_or_default();
        // Only Design has stable message IDs across offline launches. A
        // missing ID (including the end anchor) follows the newest message.
        // A live server has a screen in its place, and no timeline.
        let anchor = match self.views.timelines.get(&tab) {
            Some(timeline) if route == DESIGN && !self.views.screens.contains_key(&tab) => {
                let top = timeline.list.logical_scroll_top();
                self.messages.get(top.item_ix).map(|m| m.id.to_string())
            }
            _ => self.screen_anchor(tab, cx),
        }
        .unwrap_or_default();
        format!("{}:{hidden}:{back}:{forward}:{anchor}", token(route))
    }

    /// One record per visited server. No input text, identities, message bodies,
    /// open menus or connection information go into the file. It isn't sealed, so
    /// each feature says which of its routes may: see [`features::Feature::restore`].
    /// Of a server that someone isn't a member of, only its ID does.
    pub fn snapshot(&self, cx: &App) -> Option<String> {
        if self.live.is_some() || self.trace.is_some() {
            return None;
        }
        // Shorter histories before no layout at all.
        [MAX_HISTORY, 2, 0]
            .into_iter()
            .filter_map(|depth| self.layout(Reader::Restart(depth), cx))
            .find(|layout| layout.len() <= MAX_LAYOUT)
    }

    fn layout(&self, reader: Reader, cx: &App) -> Option<String> {
        let profile = self.profile.read(cx);
        let id = |slot: usize| profile.at(slot).map(|server| server.id.clone());
        let kept = match reader {
            Reader::Restart(_) => self.kept_tabs(),
            Reader::Window => None,
        };
        let keep = |tab: Tab| kept.as_ref().is_none_or(|kept| kept.contains(&tab));
        // While nobody is signed in, the file goes on naming what waits for them.
        let waits = || self.absent.first()?.split(' ').next();
        let shown = id(self.server).or(self.wanted.clone());
        let shown = shown.or_else(|| Some(waits()?.to_owned().into()));
        let shown = shown.unwrap_or(NOBODY.into());
        let mut out = format!("v1 {shown} {}", self.server_list);
        let mut trees = self.trees();
        if reader != Reader::Window && trees.len() > MAX_SERVERS {
            // The one on screen, and those with something open.
            trees.sort_by_key(|(server, _, _, empty)| (*server != self.server, *empty));
            trees.truncate(MAX_SERVERS);
        }
        let mut lines = trees.len();
        let open: HashSet<_> = trees.iter().filter_map(|tree| id(tree.0)).collect();
        let outside = |slot: usize| {
            let left = profile.at(slot).is_some_and(|server| !server.member);
            left && reader != Reader::Window
        };
        for (server, workspace, ratio, empty) in trees {
            let Some(code) = id(server) else {
                continue;
            };
            let empty = empty || outside(server);
            let mut leaves = workspace.root().leaves().into_iter();
            if !empty && !leaves.all(|leaf| keep(leaf.active())) {
                continue;
            }
            write!(out, "\n{code} {ratio} ").ok()?;
            if empty {
                out.push('-');
            } else {
                let tab = |tab| self.saved_tab(tab, reader, cx);
                out.push_str(&workspace.snapshot_of(keep, tab)?);
            }
        }
        // Servers that this start didn't know may be back at the next one.
        // A window of this app gets them as they are, apart from the open ones.
        let waiting = (reader != Reader::Window).then_some(&self.absent);
        for line in waiting.into_iter().flatten() {
            let code = line.split(' ').next().unwrap_or_default();
            let fits = lines < MAX_SERVERS && out.len() + line.len() < MAX_LAYOUT;
            let left = profile.slot(code).is_some_and(outside);
            if fits && !left && !open.contains(code) {
                out.push('\n');
                out.push_str(line);
                lines += 1;
            }
        }
        Some(out)
    }

    /// Each visited server's panes, their divider and whether they are empty.
    pub(super) fn trees(&self) -> Vec<(usize, &Workspace, f32, bool)> {
        let shown = (
            self.server,
            &self.workspace,
            self.saved_ratio,
            self.detached,
        );
        let mut all: Vec<_> = self
            .sessions
            .iter()
            .map(|(server, it)| (*server, &it.workspace, it.ratio, it.empty))
            .chain([shown])
            .collect();
        all.sort_by_key(|it| it.0);
        all
    }

    /// Which tabs to write if a file can't hold them all: what each server
    /// shows, beginning with this one, and then the tabs used last.
    fn kept_tabs(&self) -> Option<HashSet<Tab>> {
        let mut trees = self.trees();
        trees.retain(|(.., empty)| !empty);
        trees.sort_by_key(|(server, ..)| *server != self.server);
        let (mut open, mut kept) = (Vec::new(), HashSet::new());
        for (_, workspace, ..) in trees {
            let leaves = workspace.root().leaves();
            if kept.len() + leaves.len() <= MAX_TABS {
                kept.extend(leaves.iter().map(|leaf| leaf.active()));
            }
            open.extend(leaves.iter().flat_map(|leaf| leaf.tabs()).copied());
        }
        if open.len() <= MAX_TABS {
            return None;
        }
        let last = self.mru.iter().filter(|tab| open.contains(tab));
        for tab in last.chain(&open) {
            if kept.len() >= MAX_TABS {
                break;
            }
            kept.insert(*tab);
        }
        Some(kept)
    }

    /// Call once after Shell::open, before the first frame. Invalid files
    /// leave the original offline fixture intact.
    pub fn restore_layout(&mut self, data: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.apply_layout(data, MAX_TABS, w, cx)
    }

    /// Everything that is open, for a window that goes on with it.
    pub(super) fn window_layout(&self, cx: &App) -> Option<String> {
        if self.live.is_some() || self.trace.is_some() {
            return None;
        }
        self.layout(Reader::Window, cx)
    }

    /// `limit` is the most tabs to open, since a file can ask for any number.
    pub(super) fn apply_layout(
        &mut self,
        data: &str,
        limit: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.live.is_some() || self.trace.is_some() {
            return false;
        }
        let server = |code: &str| self.server_index(code, cx);
        let read = WindowLayout::read(data, limit, self.views.next_id, true, server);
        let Some(mut saved) = read else {
            return false;
        };
        self.absent = saved.absent;
        let shown = data.split_whitespace().nth(1).filter(|id| *id != NOBODY);
        self.wanted = shown
            .filter(|id| self.server_index(id, cx).is_none())
            .map(|id| id.to_owned().into());
        self.server_list = saved.server_list;
        let Some(current) = saved.current else {
            // Nobody is signed in to any of them yet. They open when someone is.
            return true;
        };
        self.views.history.clear();
        self.mru.clear();
        self.open_saved(saved.tabs, cx);
        self.server = current;
        let selected = saved.sessions.remove(&self.server).unwrap();
        self.sessions = saved.sessions;
        self.workspace = selected.workspace;
        self.saved_ratio = selected.ratio;
        self.detached = selected.empty;
        self.leave_samples(cx);
        self.mru.push(self.workspace.current().active());
        self.focus_server(w, cx);
        true
    }
}

impl Shell {
    fn open_saved(&mut self, tabs: Vec<(usize, Tab, SavedTab)>, cx: &mut Context<Self>) {
        for (server, id, tab) in tabs {
            self.server = server;
            if id.0 >= self.views.next_id {
                let allocated = self.allocate(tab.route, cx);
                debug_assert_eq!(allocated, id);
            }
            if tab.hidden {
                self.views.hidden.insert(id);
            }
            if !tab.back.is_empty() || !tab.forward.is_empty() {
                self.views.history.insert(id, (tab.back, tab.forward));
            }
            if let Some(place) = &tab.place {
                self.show_place(id, place, cx);
            }
            if let Some(anchor) = tab.anchor
                && let Some(item_ix) = self.messages.iter().position(|m| m.id == anchor)
                // A live server has no sample timeline.
                && let Some(timeline) = self.views.timelines.get(&id)
            {
                timeline.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
            }
        }
    }

    /// Opens the saved tabs of servers that have come since the window was
    /// restored, behind the one on screen. What doesn't fit waits on.
    pub(super) fn open_absent(&mut self, cx: &mut Context<Self>) {
        for line in std::mem::take(&mut self.absent) {
            let code = line.split(' ').next().unwrap_or_default().to_owned();
            let Some(server) = self.server_index(&code, cx) else {
                self.absent.push(line);
                continue;
            };
            if server == self.server || self.sessions.contains_key(&server) {
                // Someone has been there already, and begun anew.
                continue;
            }
            let room = MAX_TABS.saturating_sub(self.open_tabs().len());
            self.open_line(server, &line, room, cx);
        }
    }

    /// Opens the tabs of a server that someone chooses, however many there are.
    /// Otherwise it would begin anew, and they would be gone.
    pub(super) fn open_waiting(&mut self, server: usize, cx: &mut Context<Self>) {
        let Some(id) = self.profile.read(cx).at(server).map(|it| it.id.clone()) else {
            return;
        };
        let waits = |line: &String| line.split(' ').next() == Some(&*id);
        if !self.sessions.contains_key(&server)
            && let Some(at) = self.absent.iter().position(waits)
        {
            let line = self.absent.remove(at);
            self.open_line(server, &line, usize::MAX, cx);
        }
    }

    fn open_line(&mut self, server: usize, line: &str, room: usize, cx: &mut Context<Self>) {
        let shown = self.server;
        let code = line.split(' ').next().unwrap_or_default();
        let known = |it: &str| (it == code).then_some(server);
        let layout = format!("v1 {code} false\n{line}");
        let next = self.views.next_id;
        if let Some(saved) = WindowLayout::read(&layout, room, next, false, known) {
            self.absent.extend(saved.absent);
            self.open_saved(saved.tabs, cx);
            self.sessions.extend(saved.sessions);
            self.server = shown;
        }
    }
}

/// In place of a server that was on screen, if nobody was signed in to any.
const NOBODY: &str = "-";

/// A saved layout without anything about these servers, for a file that no window
/// writes again.
pub fn without_servers(layout: &str, gone: &[SharedString]) -> String {
    let is_gone = |code: Option<&str>| gone.iter().any(|id| code == Some(&**id));
    let mut lines = layout.lines();
    let mut head: Vec<_> = lines.next().unwrap_or_default().split(' ').collect();
    if is_gone(head.get(1).copied()) {
        head[1] = NOBODY;
    }
    let mut out = head.join(" ");
    for line in lines.filter(|line| !is_gone(line.split(' ').next())) {
        out.push('\n');
        out.push_str(line);
    }
    out
}

struct WindowLayout {
    /// `None` if none of the servers is there.
    current: Option<usize>,
    server_list: bool,
    sessions: HashMap<usize, Session>,
    tabs: Vec<(usize, Tab, SavedTab)>,
    /// The lines of servers that aren't there now, or have too many tabs.
    absent: Vec<String>,
}

impl WindowLayout {
    #[cfg(test)]
    fn parse(data: &str, next: u64) -> Option<Self> {
        let server = |code: &str| SERVERS.iter().position(|s| s.0 == code);
        Self::read(data, MAX_TABS, next, true, server)
    }

    fn read(
        data: &str,
        limit: usize,
        mut next: u64,
        // Whether the shell still has the views that it began with.
        first: bool,
        server: impl Fn(&str) -> Option<usize>,
    ) -> Option<Self> {
        let mut lines = data.lines();
        let mut header = lines.next()?.split_whitespace();
        if header.next()? != "v1" {
            return None;
        }
        let code = header.next()?;
        let current = server(code);
        let mut full = Vec::new();
        let server_list = header.next()?.parse().ok()?;
        if header.next().is_some() {
            return None;
        }
        let mut tabs = Vec::new();
        let mut open_tabs = 0;
        let mut sessions = HashMap::new();
        let mut absent = Vec::new();
        // The initial shell has one view of each of these routes on server
        // zero. Keep its Design and Roadmap connector endpoints intact.
        let mut used = [!first; INBOX.0 as usize + 1];
        for line in lines {
            let mut fields = line.splitn(3, ' ');
            let code = fields.next()?;
            let Some(index) = server(code) else {
                // Signed out, or not signed in yet. The others still return.
                if valid_id(code) && absent.len() < MAX_SERVERS {
                    absent.push(line.to_owned());
                }
                continue;
            };
            let ratio = fields.next()?.parse::<f32>().ok()?;
            if sessions.contains_key(&index) || !(0.0..=1.0).contains(&ratio) {
                return None;
            }
            let mut register = |tab: SavedTab| {
                let id = if index == 0
                    && tab.route.0 < used.len() as u64
                    && !std::mem::replace(&mut used[tab.route.0 as usize], true)
                {
                    tab.route
                } else {
                    next += 1;
                    Tab(next - 1)
                };
                tabs.push((index, id, tab));
                Some(id)
            };
            let tree = fields.next()?;
            // Only tabs have a colon.
            let count = tree.split(' ').filter(|word| word.contains(':')).count();
            if count > MAX_TABS && limit != usize::MAX {
                return None;
            }
            if open_tabs + count > limit {
                // One server too many costs only itself, and only for now.
                absent.push(line.to_owned());
                full.push(index);
                continue;
            }
            let empty = tree == "-";
            let workspace = if empty {
                Workspace::new(
                    CHAT,
                    register(SavedTab {
                        route: INBOX,
                        hidden: false,
                        back: vec![],
                        forward: vec![],
                        anchor: None,
                        place: None,
                    })?,
                )
            } else {
                Workspace::from_snapshot(tree, |token| {
                    open_tabs += 1;
                    if open_tabs > limit {
                        return None;
                    }
                    register(SavedTab::parse(token)?)
                })?
            };
            sessions.insert(
                index,
                Session {
                    workspace,
                    ratio,
                    memory: HashMap::new(),
                    empty,
                },
            );
        }
        let current = match current {
            Some(shown) if sessions.contains_key(&shown) => Some(shown),
            Some(shown) if !full.contains(&shown) => return None,
            // Without the one that was on screen, the first one takes its place.
            _ => sessions.keys().min().copied(),
        };
        let something = current.is_some() || !absent.is_empty();
        (something || code == NOBODY).then_some(Self {
            current,
            server_list,
            sessions,
            tabs,
            absent,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::shell;
    use core::prelude::v1::test;

    #[test]
    fn restart_restores_servers_and_duplicate_tabs_without_draft_text() {
        let (mut v, s) = shell();
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.server_list = true;
                s.navigate(GENERAL, w, cx);
                s.show_other(CHAT, w, cx);
                s.views.hidden.insert(s.workspace.current().active());
                s.switch_server(1, w, cx);
                s.navigate(THEO, w, cx);
            })
        });
        v.run_until_parked();
        v.simulate_keystrokes("s e c r e t");
        v.run_until_parked();
        let saved = v.update(|_, cx| {
            let s = s.read(cx);
            assert_eq!(
                s.editor(s.workspace.current().active()).read(cx).content,
                "secret"
            );
            s.snapshot(cx).unwrap()
        });
        assert!(!saved.contains("secret"));

        let (mut v, s) = shell();
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                let original = s.snapshot(cx);
                assert!(!s.restore_layout(
                    &format!("{saved}\nFW 0.4 0 L 0 0 1 99:false:::"),
                    w,
                    cx
                ));
                assert_eq!(s.snapshot(cx), original);
                assert!(s.restore_layout(&saved, w, cx));
                assert_eq!(s.snapshot(cx).unwrap(), saved);
                let active = s.workspace.current().active();
                assert_eq!(s.server, 1);
                assert_eq!(s.views.routes[&active], THEO);
                assert!(s.editor(active).read(cx).content.is_empty());
                s.switch_server(0, w, cx);
                let other = s.workspace.current().active();
                assert!(s.views.hidden.contains(&other));
                let first = s.workspace.root().leaf(CHAT).unwrap().active();
                assert_ne!(first, other);
                assert_eq!(s.views.routes[&first], GENERAL);
                assert_eq!(s.views.routes[&other], GENERAL);
                assert_eq!(s.views.history[&first].0.last(), Some(&DESIGN));
            })
        });
        v.run_until_parked();
    }

    #[test]
    fn moving_a_tab_waits_for_the_destination_and_preserves_reopen_history() {
        let (mut v, source) = shell();
        let request = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = request.clone();
        v.update(|_, cx| {
            cx.subscribe(&source, move |_, event: &MoveToWindow, _| {
                capture.replace(Some(event.clone()));
            })
            .detach();
            source.update(cx, |s, cx| s.join_desktop(None, cx));
        });
        v.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-n"
        } else {
            "ctrl-shift-n"
        });
        v.run_until_parked();
        let request = request.take().unwrap();
        v.update(|w, cx| {
            source.update(cx, |s, cx| {
                assert_eq!(s.workspace.current().active(), DESIGN);
                let parsed = WindowLayout::parse(&request.layout, 11).unwrap();
                assert_eq!(parsed.tabs.len(), 1);
                assert_eq!(parsed.tabs[0].2.back, [GENERAL]);
                s.finish_move(&request, false, w, cx);
                assert_eq!(s.workspace.current().active(), DESIGN);
                // It has been somewhere else meanwhile, so it is another screen.
                let mut before = request.clone();
                before.work = s.work_in(1, DESIGN, cx);
                s.finish_move(&before, true, w, cx);
                assert_eq!(s.workspace.current().active(), DESIGN);
                s.finish_move(&request, true, w, cx);
                assert!(s.workspace.root().owner(DESIGN).is_none());
                assert!(s.views.closed[0].is_empty());
            })
        });
    }

    #[test]
    fn a_server_that_is_gone_costs_only_its_own_tabs() {
        let known = "RS 0.5 0 L 0 0 1 4:false:::";
        let gone = "srv-9 0.4 1 L 1 0 2 2:false::: board/card/7:false:::";
        let (mut v, s) = shell();
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                assert!(s.restore_layout(&format!("v1 srv-9 true\n{gone}\n{known}"), w, cx));
                assert_eq!(s.server, 0);
                assert_eq!(s.open_tabs().len(), 1);
                // Its tabs are still in the file when it comes back.
                let saved = s.snapshot(cx).unwrap();
                assert_eq!(saved, format!("v1 RS true\n{known}\n{gone}"));
            })
        });
        // They open once someone signs in, and the window stays where it is.
        let server = |id: &'static str| profile::Server {
            id: id.into(),
            ..profile::Profile::default().servers[0].clone()
        };
        let sign_in = |v: &mut VisualTestContext, s: &Entity<Shell>, id: &'static str| {
            v.update(|_, cx| {
                s.update(cx, |s, cx| {
                    let mut profile = s.profile.read(cx).clone();
                    profile.servers.push(server(id));
                    s.set_profile(profile, cx).unwrap();
                })
            });
            v.run_until_parked();
        };
        sign_in(&mut v, &s, "srv-9");
        v.update(|_, cx| {
            let s = s.read(cx);
            assert_eq!((s.server, s.open_tabs().len()), (0, 3));
            assert!(s.absent.is_empty());
            // Nothing here takes the card, so its tab shows the inbox.
            let saved = s.snapshot(cx).unwrap();
            assert!(saved.starts_with(&format!("v1 RS true\n{known}\nsrv-9 0.4 ")));
            assert!(saved.ends_with(" 2:false::: 10:false:::"), "{saved}");
        });

        // Also if nobody was signed in to any of them at the start.
        let (mut v, s) = shell();
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                let before = s.open_tabs();
                assert!(s.restore_layout(&format!("v1 srv-9 true\n{gone}"), w, cx));
                assert_eq!(s.open_tabs(), before);
                assert!(s.snapshot(cx).unwrap().ends_with(gone));
            })
        });
        sign_in(&mut v, &s, "srv-8");
        v.update(|_, cx| assert_eq!(s.read(cx).absent, [gone]));
        sign_in(&mut v, &s, "srv-9");
        v.update(|_, cx| {
            let s = s.read(cx);
            let there = s.open_tabs().into_iter().filter(|(server, _)| *server == 5);
            assert_eq!(there.count(), 2);
        });
    }

    /// 64 tabs, so that those of North Bay have to wait.
    fn full(v: &mut VisualTestContext, s: &Entity<Shell>) {
        let many = " 2:false:::".repeat(MAX_TABS - 2);
        let layout = format!(
            "v1 RS true\nRS 0.5 0 L 0 0 {} 1:false::: 6:false:::{many}\n\
             NB 0.5 0 L 0 0 2 2:false::: 6:false:::",
            MAX_TABS
        );
        v.update(|w, cx| s.update(cx, |s, cx| assert!(s.restore_layout(&layout, w, cx))));
        v.run_until_parked();
        v.update(|_, cx| {
            let s = s.read(cx);
            assert_eq!((s.open_tabs().len(), s.absent.len()), (MAX_TABS, 1));
        });
    }

    #[test]
    fn a_form_comes_back_from_the_tray_beside_a_server_that_waits() {
        let (mut v, parked) = shell();
        v.update(|_, cx| parked.update(cx, |s, cx| s.join_desktop(None, cx)));
        full(&mut v, &parked);
        v.update(|_, cx| {
            parked.update(cx, |s, cx| {
                let (_, tab) = s.open_tabs()[0];
                let title = s.views.boards[&tab].fields()[1].clone();
                title.update(cx, |f, cx| f.restore("Bring a lamp".into(), cx));
            })
        });
        v.run_until_parked();
        let window = v.cx.open_window(size(px(1440.), px(900.)), Shell::new);
        window
            .update(&mut v.cx, |s, w, cx| {
                s.join_desktop(Some(&parked), cx);
                assert_eq!(s.take_over(&parked, w, cx), [""; 0]);
                let (_, tab) = s.open_tabs()[0];
                let title = s.views.boards[&tab].fields()[1];
                assert_eq!(title.read(cx).content, "Bring a lamp");
                assert_eq!(s.absent, parked.read(cx).absent);
            })
            .unwrap();
    }

    #[test]
    fn a_waiting_server_shows_its_tabs_as_soon_as_someone_goes_there() {
        // With and without room for them by then.
        for room in [true, false] {
            let (mut v, s) = shell();
            full(&mut v, &s);
            v.update(|w, cx| {
                s.update(cx, |s, cx| {
                    for (_, tab) in s.open_tabs().into_iter().rev().take(9 * usize::from(room)) {
                        s.command(Command::Close(tab), w, cx);
                    }
                    s.switch_server(1, w, cx);
                    let tabs = s.workspace.current().tabs().iter();
                    let routes: Vec<_> = tabs.map(|tab| s.views.routes[tab]).collect();
                    assert_eq!(routes, [THEO, GENERAL], "room: {room}");
                    assert!(s.absent.is_empty());
                })
            });
        }
    }

    #[test]
    fn signing_out_of_a_waiting_server_forgets_its_tabs() {
        let (mut v, s) = shell();
        full(&mut v, &s);
        let mut without = profile::Profile::default();
        without.servers.retain(|server| server.id != "NB");
        for profile in [without, profile::Profile::default()] {
            v.update(|_, cx| s.update(cx, |s, cx| s.set_profile(profile, cx).unwrap()));
            v.run_until_parked();
            v.update(|_, cx| assert!(s.read(cx).absent.is_empty()));
        }
        // Whoever signs in again begins anew.
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.switch_server(1, w, cx);
                let tab = s.workspace.current().active();
                assert_eq!(s.workspace.current().tabs().len(), 1);
                assert_eq!(s.views.routes[&tab], INBOX);
            })
        });
    }

    #[test]
    fn a_layout_forgets_servers_without_a_window() {
        let saved = "v1 a true\na 0.5 0 L 0 0 1 board/card/7:false:::\nab 0.4 -\nb 0.5 -";
        let without = |gone: &[&'static str]| {
            let gone: Vec<SharedString> = gone.iter().map(|id| (*id).into()).collect();
            without_servers(saved, &gone)
        };
        assert_eq!(without(&["c"]), saved);
        assert_eq!(without(&["a"]), "v1 - true\nab 0.4 -\nb 0.5 -");
        let head = "v1 a true\na 0.5 0 L 0 0 1 board/card/7:false:::";
        assert_eq!(without(&["b", "ab"]), head);
        // What is left can be read.
        for gone in [&["a"][..], &["a", "ab", "b"]] {
            let (mut v, s) = shell();
            let left = without(gone);
            v.update(|w, cx| s.update(cx, |s, cx| assert!(s.restore_layout(&left, w, cx))));
        }
    }

    #[test]
    fn a_long_history_of_discarded_places_is_not_searched_for_ever() {
        let mut far = vec![GENERAL];
        far.extend(vec![THEO; MAX_INSPECTED + 50]);
        let near = Reader::Restart(2);
        assert_eq!(near.history(&far), "2,2");
        // The sample discards nothing, so look at the bound itself.
        assert_eq!(
            Reader::Restart(usize::MAX).history(&far).split(',').count(),
            MAX_INSPECTED
        );
    }

    #[test]
    fn a_layout_has_a_bounded_number_of_servers() {
        let (mut v, s) = shell();
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                let mut profile = profile::Profile::default();
                for n in 0..600 {
                    profile.servers.push(profile::Server {
                        id: format!("{n:0>100}").into(),
                        ..profile.servers[0].clone()
                    });
                }
                s.set_profile(profile, cx).unwrap();
                for server in (4..604).chain([300]) {
                    s.switch_server(server, w, cx);
                    if server != 300 {
                        let tab = s.workspace.current().active();
                        s.command(Command::Close(tab), w, cx);
                    }
                }
                s.visit(GENERAL, false, true, false, w, cx);
                let saved = s.snapshot(cx).unwrap();
                assert_eq!(saved.lines().count(), 1 + MAX_SERVERS);
                assert!(saved.contains(" 6:false:::"), "the one on screen stays");
            })
        });
    }

    #[test]
    fn only_unambiguous_sessions_are_accepted() {
        let empty = "v1 RS true\nRS 0.5 -";
        assert!(WindowLayout::parse(empty, 11).unwrap().sessions[&0].empty);
        for bad in [
            "v1 RS true\nNB 0.5 -",
            "v1 RS true\nRS 0.5 -\nRS 0.5 -",
            "v1 RS true\nRS NaN -",
            "v1 RS true\nRS 0.5 0 L 0 0 1 2:maybe:::",
            "v1 RS true\nRS 0.5 0 L 0 0 1 2:false::",
        ] {
            assert!(WindowLayout::parse(bad, 11).is_none(), "{bad}");
        }
        // Earlier versions saved a discarded tab with the history and place of
        // what it had shown. That costs the tab those, and not the window.
        for (tab, route, back) in [
            ("2:false:4::", THEO, vec![]),
            ("4:false:::1", ROADMAP, vec![]),
            ("0:false:6,99,4,2::here", DESIGN, vec![GENERAL, THEO]),
            ("10:false:board/card/7,6::comment-2", INBOX, vec![GENERAL]),
        ] {
            let saved = format!("v1 RS true\nRS 0.5 0 L 0 0 1 {tab}");
            let read = WindowLayout::parse(&saved, 11).expect(tab);
            assert_eq!((read.tabs[0].2.route, &read.tabs[0].2.back), (route, &back));
            assert_eq!(read.tabs[0].2.anchor, None);
        }
        let at_limit = format!(
            "v1 RS true\nRS 0.5 -\nNB 0.5 0 L 0 0 64{}",
            " 2:false:::".repeat(64)
        );
        assert!(WindowLayout::parse(&at_limit, 11).is_some());
        // One server more than fits waits, and the others open.
        let line = "OT 0.5 0 L 0 0 1 2:false:::";
        let read = WindowLayout::parse(&format!("{at_limit}\n{line}"), 11).unwrap();
        assert_eq!(
            (read.sessions.len(), read.absent),
            (2, vec![line.to_owned()])
        );
        let too_many = at_limit.replace("0 0 64", "0 0 65") + " 2:false:::";
        assert!(WindowLayout::parse(&too_many, 11).is_none());
    }
}
