//! What the shell's own frame shows: the account, its servers and how much
//! waits on each. A client fills this model from a server, and every window
//! follows it. The screens are apart from it: each feature goes live when it
//! registers with [`features::register`], one at a time.
use super::*;
use aulora_workspace::valid_id;
use std::sync::{Arc, LazyLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
    #[default]
    Online,
    Away,
    DoNotDisturb,
    Offline,
}
impl Presence {
    pub fn name(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Away => "Away",
            Self::DoNotDisturb => "Do not disturb",
            Self::Offline => "Offline",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: SharedString,
    pub presence: Presence,
}

/// One server the account is signed in to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// Names the server in links and saved layouts. See `valid_id`.
    pub id: SharedString,
    pub name: SharedString,
    /// Two letters for the server column.
    pub monogram: SharedString,
    /// Mentions, direct messages and replies to the reader.
    pub for_you: u32,
    /// New activity with nothing for the reader.
    pub unread: bool,
    /// Shows real data. Sample screens never open on such a server: a feature
    /// that isn't registered says that it isn't available yet.
    pub live: bool,
    /// Not once the server says that this person isn't in the workspace. What was open
    /// there then stays out of the file with the tabs.
    pub member: bool,
    /// Who is signed in there, if that isn't [`Profile::account`]. One server's
    /// name for someone is never shown on another.
    pub account: Option<Account>,
}

/// Stands for a server while nobody is signed in to any. No server can have this ID.
static NOBODY: LazyLock<Server> = LazyLock::new(|| Server {
    id: "".into(),
    name: "Aulora".into(),
    monogram: "".into(),
    for_you: 0,
    unread: false,
    live: true,
    member: true,
    account: None,
});

impl Server {
    /// The name with what waits there, for readers.
    pub(super) fn label(&self) -> SharedString {
        match (self.for_you, self.unread) {
            (0, false) => self.name.clone(),
            (0, true) => format!("{}, unread", self.name).into(),
            (1, _) => format!("{}, 1 mention", self.name).into(),
            (n, _) => format!("{}, {n} mentions", self.name).into(),
        }
    }
}

/// The badge of one rail tile on the current server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Badge {
    pub count: u32,
    /// The tile's whole accessible name, such as `GitHub, 2 review requests`.
    pub label: SharedString,
}

/// A picture that is ready to draw.
#[derive(Clone)]
pub enum Drawing {
    /// Someone uploaded it.
    Loaded(Arc<RenderImage>),
    /// The app made it itself.
    Made(Arc<Image>),
}

impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Loaded(one), Self::Loaded(other)) => Arc::ptr_eq(one, other),
            (Self::Made(one), Self::Made(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }
}
impl Eq for Drawing {}

impl std::fmt::Debug for Drawing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Loaded(_) => "Loaded",
            Self::Made(_) => "Made",
        })
    }
}

impl From<Drawing> for ImageSource {
    fn from(drawing: Drawing) -> Self {
        match drawing {
            Drawing::Loaded(image) => image.into(),
            Drawing::Made(image) => image.into(),
        }
    }
}

/// What the frame shows of a server besides letters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    pub logo: Option<Drawing>,
    /// Of whoever is signed in there.
    pub face: Option<Drawing>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub account: Account,
    /// In the order that the column shows them in.
    pub servers: Vec<Server>,
    /// The ID that each slot belongs to. Windows keep tabs, drafts and closed
    /// tabs by slot, so a server keeps its own wherever it stands. No slot is
    /// ever given to another server.
    slots: Vec<SharedString>,
    /// By the feature's ID.
    pub badges: HashMap<SharedString, Badge>,
    /// By the server's ID. Letters stand in for those that aren't here.
    pub pictures: HashMap<SharedString, Pictures>,
}

/// A profile the shell can't show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadProfile {
    /// Missing, repeated or not usable in a link.
    ServerId,
}

impl Default for Profile {
    /// The sample of 01g.
    fn default() -> Self {
        let servers = SERVERS
            .into_iter()
            .enumerate()
            .map(|(i, (id, name))| Server {
                id: id.into(),
                name: name.into(),
                monogram: id.into(),
                for_you: if i == 1 { 2 } else { 0 },
                unread: i == 2,
                live: false,
                member: true,
                account: None,
            });
        let badge = |id: &'static str, count, label: &'static str| {
            let label = label.into();
            (id.into(), Badge { count, label })
        };
        let servers: Vec<_> = servers.collect();
        Self {
            slots: servers.iter().map(|server| server.id.clone()).collect(),
            account: Account {
                name: "Eli Rowan".into(),
                presence: Presence::Online,
            },
            servers,
            badges: HashMap::from([
                badge("chat", 4, "Chat and Calls, 4 for you, more unread"),
                badge("github", 2, "GitHub, 2 review requests"),
                badge("meetings", 0, "Meetings, Roadmap sync starts at 11:00"),
            ]),
            pictures: HashMap::new(),
        }
    }
}

impl Profile {
    /// Nobody is signed in to a server. Cover the window with [`Shell::set_cover`]
    /// meanwhile, since it has nothing to show.
    pub fn nobody() -> Self {
        Self {
            account: Account {
                name: "".into(),
                presence: Presence::Offline,
            },
            servers: vec![],
            slots: vec![],
            badges: HashMap::new(),
            pictures: HashMap::new(),
        }
    }

    /// Where everything of this server is kept, for as long as the app runs.
    /// `None` if the account isn't signed in to it.
    pub(super) fn slot(&self, id: &str) -> Option<usize> {
        let slot = self.slots.iter().position(|known| **known == *id)?;
        self.at(slot).map(|_| slot)
    }
    /// The server of a slot, unless someone has signed out of it.
    pub(super) fn at(&self, slot: usize) -> Option<&Server> {
        let id = self.slots.get(slot)?;
        self.servers.iter().find(|server| server.id == *id)
    }
    /// The server of each slot.
    pub(super) fn ids(&self) -> Vec<Option<SharedString>> {
        let slots = 0..self.slots.len();
        slots.map(|slot| Some(self.at(slot)?.id.clone())).collect()
    }
    /// The slots of the servers in the order that they are shown in.
    pub(super) fn shown(&self) -> impl Iterator<Item = (usize, &Server)> {
        let servers = self.servers.iter();
        servers.filter_map(|server| Some((self.slot(&server.id)?, server)))
    }

    fn check(&self) -> Result<(), BadProfile> {
        let mut seen = std::collections::HashSet::new();
        let good = |server: &Server| valid_id(&server.id) && seen.insert(server.id.clone());
        if self.servers.iter().all(good) {
            Ok(())
        } else {
            Err(BadProfile::ServerId)
        }
    }
}

impl Shell {
    pub(super) fn server_info<'a>(&self, cx: &'a App) -> &'a Server {
        let profile = self.profile.read(cx);
        // Another window can have signed out of this one a moment ago.
        let shown = profile.at(self.server).or(profile.servers.first());
        shown.unwrap_or(&NOBODY)
    }

    /// Who is signed in to the server that is shown.
    pub(super) fn account<'a>(&self, cx: &'a App) -> &'a Account {
        let own = self.server_info(cx).account.as_ref();
        own.unwrap_or(&self.profile.read(cx).account)
    }

    /// Where the shown server stands among the others.
    pub(super) fn server_place(&self, cx: &App) -> usize {
        let mut shown = self.profile.read(cx).shown();
        shown
            .position(|(slot, _)| slot == self.server)
            .unwrap_or_default()
    }

    pub(super) fn server_index(&self, id: &str, cx: &App) -> Option<usize> {
        self.profile.read(cx).slot(id)
    }

    /// Shows new data in every window that shares the profile. Tabs and focus
    /// stay as they are, in whichever order the servers come. Whatever belongs to
    /// a server that is no longer there goes at once, also what isn't saved. If
    /// someone signs out, ask about [`Self::unsaved_on`] first.
    pub fn set_profile(
        &mut self,
        mut profile: Profile,
        cx: &mut Context<Self>,
    ) -> Result<(), BadProfile> {
        profile.check()?;
        let mut slots = self.profile.read(cx).slots.clone();
        for server in &profile.servers {
            if !slots.contains(&server.id) {
                slots.push(server.id.clone());
            }
        }
        // Nobody's slot, while there is no server.
        if profile.servers.is_empty() && !slots.contains(&NOBODY.id) {
            slots.push(NOBODY.id.clone());
        }
        // Before any window draws the new servers.
        self.fit_servers(slots.len(), cx);
        profile.slots = slots;
        self.profile.update(cx, |shown, cx| {
            *shown = profile;
            cx.notify();
        });
        Ok(())
    }

    /// Fits this window to the servers of the shared profile.
    pub(super) fn follow_profile(&mut self, cx: &mut Context<Self>) {
        let count = self.profile.read(cx).slots.len();
        self.fit_servers(count, cx);
        self.leave_servers(count, cx);
        self.open_absent(cx);
        self.leave_samples(cx);
        // A server that went live has other things to find.
        self.lookup.dirty = true;
    }

    /// A new tab for a server that isn't necessarily the one on screen.
    fn allocate_on(&mut self, server: usize, route: Tab, cx: &mut Context<Self>) -> Tab {
        let shown = std::mem::replace(&mut self.server, server);
        let tab = self.allocate(route, cx);
        self.server = shown;
        tab
    }

    fn workspace_of(&mut self, server: usize) -> Option<&mut Workspace> {
        if server == self.server {
            Some(&mut self.workspace)
        } else {
            self.sessions.get_mut(&server).map(|it| &mut it.workspace)
        }
    }

    /// Whether a window loses work if someone signs out of this server.
    pub fn unsaved_on(&self, id: &str, cx: &App) -> bool {
        let Some(slot) = self.server_index(id, cx) else {
            return false;
        };
        let mut tabs = self.open_tabs().into_iter();
        let mut drafts = self.views.drafts.iter();
        tabs.any(|(server, tab)| server == slot && self.unsaved_in(tab, cx))
            || !self.shared_work(Some(id), cx).is_empty()
            || drafts.any(|((server, _), text)| *server == slot && !text.trim().is_empty())
    }

    /// Forgets the servers that are no longer in the profile, and shows another
    /// one if this window was on one of them.
    fn leave_servers(&mut self, count: usize, cx: &mut Context<Self>) {
        let profile = self.profile.read(cx);
        let gone: Vec<_> = (0..count).filter(|it| profile.at(*it).is_none()).collect();
        // What was on screen when the app ended comes first, once it is there.
        let wanted = self.wanted.as_ref().and_then(|id| profile.slot(id));
        let first = profile.shown().next().map(|(slot, _)| slot);
        let nobody = || profile.slots.iter().position(|id| *id == NOBODY.id);
        let next = wanted.or(first).or_else(nobody);
        if gone.contains(&self.server)
            && let Some(next) = next
            && next != self.server
        {
            if wanted.is_some() {
                self.wanted = None;
            }
            // A menu or a question can be about what goes now.
            self.popup = None;
            self.show_server(next, cx);
            self.arrived = true;
        }
        let shown = self.server;
        for slot in gone.into_iter().filter(|slot| *slot != shown) {
            self.forget_server(slot, cx);
        }
    }

    fn forget_server(&mut self, slot: usize, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.remove(&slot) {
            let leaves = session.workspace.root().leaves();
            let tabs: Vec<_> = leaves.iter().flat_map(|it| it.tabs()).copied().collect();
            for tab in tabs {
                self.views.history.remove(&tab);
                self.forget_tab(tab);
            }
        }
        // Its saved tabs can still wait for room.
        let id = self.profile.read(cx).slots[slot].clone();
        debug_assert_ne!(slot, self.server);
        self.absent
            .retain(|line| line.split(' ').next() != Some(&*id));
        self.copies.forget(slot);
        self.views.closed[slot].clear();
        self.design_tail[slot].clear();
        let gone = |(server, _): &drafts::DraftKey| *server == slot;
        self.views.drafts.retain(|key, _| !gone(key));
        self.views.replies.retain(|key, _| !gone(key));
        self.views.edits.retain(|(_, key), _| !gone(key));
        self.views.local_history.retain(|key, _| !gone(key));
        if let Some(shared) = self.shared_chat.clone() {
            shared.update(cx, |shared, _| shared.forget(gone));
        }
        // All windows share these, and each of them comes here.
        self.boards
            .update(cx, |all, _| all[slot] = Default::default());
        self.notes
            .update(cx, |all, _| all[slot] = Default::default());
        let schedules = &self.schedules;
        schedules.update(cx, |all, _| all[slot] = Default::default());
    }

    /// What was written in a sample conversation goes with it, or quitting would
    /// ask about messages that nobody can find or send.
    fn leave_sample_drafts(&mut self, live: &[usize], cx: &mut Context<Self>) {
        let gone = |(server, route): &drafts::DraftKey| {
            live.contains(server) && features::typed(*route).is_none()
        };
        self.views.drafts.retain(|key, _| !gone(key));
        self.views.replies.retain(|key, _| !gone(key));
        self.views.edits.retain(|(_, key), _| !gone(key));
        if let Some(shared) = self.shared_chat.clone() {
            shared.update(cx, |shared, _| shared.forget(gone));
        }
    }

    /// Closes the sample tabs of servers that have gone live. What they show
    /// doesn't exist there.
    pub(super) fn leave_samples(&mut self, cx: &mut Context<Self>) {
        let servers = self.profile.read(cx).shown();
        let live = servers.filter(|(_, server)| server.live);
        let live: Vec<_> = live.map(|(slot, _)| slot).collect();
        self.leave_sample_drafts(&live, cx);
        let shown = self.server;
        for server in live {
            let open: Vec<_> = self.views.routes.keys().copied().collect();
            let Some(workspace) = self.workspace_of(server) else {
                continue;
            };
            let root = workspace.root();
            let tabs = open.into_iter().filter(|tab| root.owner(*tab).is_some());
            let tabs: Vec<_> = tabs.collect();
            let screens = &self.views.screens;
            let samples: Vec<_> = tabs
                .iter()
                .copied()
                .filter(|tab| !screens.contains_key(tab))
                .collect();
            if samples.is_empty() {
                continue;
            }
            if samples.len() == tabs.len() {
                let inbox = self.allocate_on(server, INBOX, cx);
                if let Some(workspace) = self.workspace_of(server) {
                    *workspace = Workspace::new(CHAT, inbox);
                }
            } else if let Some(workspace) = self.workspace_of(server) {
                for tab in &samples {
                    workspace.close(*tab);
                }
            }
            for tab in samples {
                self.views.history.remove(&tab);
                self.forget_tab(tab);
            }
            // Focus may have been in one of them.
            if server == shown {
                self.memory.clear();
                self.refocus = true;
            } else if let Some(session) = self.sessions.get_mut(&server) {
                session.memory.clear();
            }
        }
    }

    /// Makes room for sample data and closed tabs on every server.
    pub(super) fn fit_servers(&mut self, count: usize, cx: &mut Context<Self>) {
        fn fit<T: Default + 'static>(all: &Entity<Vec<T>>, count: usize, cx: &mut App) {
            if all.read(cx).len() < count {
                all.update(cx, |all, _| all.resize_with(count, T::default));
            }
        }
        fit(&self.boards, count, cx);
        fit(&self.notes, count, cx);
        fit(&self.schedules, count, cx);
        let count = count.max(self.views.closed.len());
        self.views.closed.resize_with(count, Vec::new);
        self.design_tail.resize_with(count, Vec::new);
        while self.server_tiles.len() < count {
            self.server_tiles.push(cx.focus_handle().tab_stop(true));
        }
    }
}

#[cfg(test)]
mod tests;
