//! What the shell's own frame shows: the account, its servers and how much
//! waits on each. A client fills this model from a server, and every window
//! follows it. The screens are apart from it: each feature goes live when it
//! registers with [`features::register`], one at a time.
use super::*;
use aulora_workspace::valid_id;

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
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub account: Account,
    pub servers: Vec<Server>,
    /// By the feature's ID.
    pub badges: HashMap<SharedString, Badge>,
}

/// A profile the shell can't show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadProfile {
    /// The shell always shows one server.
    NoServer,
    /// Missing, repeated or not usable in a link.
    ServerId,
    /// Tabs, drafts and closed tabs are kept by position, so servers can only
    /// be added at the end. Signing out of one needs a new shell.
    Order,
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
            });
        let badge = |id: &'static str, count, label: &'static str| {
            let label = label.into();
            (id.into(), Badge { count, label })
        };
        Self {
            account: Account {
                name: "Eli Rowan".into(),
                presence: Presence::Online,
            },
            servers: servers.collect(),
            badges: HashMap::from([
                badge("chat", 4, "Chat and Calls, 4 for you, more unread"),
                badge("github", 2, "GitHub, 2 review requests"),
                badge("meetings", 0, "Meetings, Roadmap sync starts at 11:00"),
            ]),
        }
    }
}

impl Profile {
    fn check(&self) -> Result<(), BadProfile> {
        if self.servers.is_empty() {
            return Err(BadProfile::NoServer);
        }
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
        &self.profile.read(cx).servers[self.server]
    }

    pub(super) fn server_index(&self, id: &str, cx: &App) -> Option<usize> {
        let servers = &self.profile.read(cx).servers;
        servers.iter().position(|server| &*server.id == id)
    }

    /// Shows new data in every window that shares the profile. Tabs and focus
    /// stay as they are.
    pub fn set_profile(
        &mut self,
        profile: Profile,
        cx: &mut Context<Self>,
    ) -> Result<(), BadProfile> {
        profile.check()?;
        let old = &self.profile.read(cx).servers;
        let kept = old.len() <= profile.servers.len()
            && old.iter().zip(&profile.servers).all(|(a, b)| a.id == b.id);
        if !kept {
            return Err(BadProfile::Order);
        }
        // Before any window draws the new servers.
        self.fit_servers(profile.servers.len(), cx);
        self.profile.update(cx, |shown, cx| {
            *shown = profile;
            cx.notify();
        });
        Ok(())
    }

    /// Fits this window to the servers of the shared profile.
    pub(super) fn follow_profile(&mut self, cx: &mut Context<Self>) {
        let count = self.profile.read(cx).servers.len();
        self.fit_servers(count, cx);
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
        let servers = &self.profile.read(cx).servers;
        let live: Vec<_> = (0..servers.len()).filter(|i| servers[*i].live).collect();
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
