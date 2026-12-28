//! The one permission to close or replace what a tab shows. Whatever would take
//! a screen away asks here first, so no way out of a tab forgets the work in it.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

/// The unsaved work of one tab at one moment. Two of these are equal only if it
/// is the same screen, with nothing changed since. Every question about work and
/// every move of a tab compares them, so nobody loses what they weren't asked
/// about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Work {
    server: usize,
    tab: Tab,
    route: Tab,
    mount: Option<u64>,
    revision: u64,
}

/// What would take a tab's screen away.
#[derive(Clone, Copy)]
pub(super) enum Leaving {
    Close(Tab),
    /// Back in the tab's history, or forward if true.
    Go(Tab, bool),
}

impl Shell {
    /// Every open tab with its server, from left to right.
    pub(crate) fn open_tabs(&self) -> Vec<(usize, Tab)> {
        let mut all = Vec::new();
        for (server, workspace, _, empty) in self.trees() {
            // An empty pane still remembers the tab it had.
            if !empty {
                let leaves = workspace.root().leaves();
                let tabs = leaves.iter().flat_map(|leaf| leaf.tabs());
                all.extend(tabs.map(|tab| (server, *tab)));
            }
        }
        all
    }

    /// Whether closing this window loses work, on any of its servers. Drafts
    /// don't count, since they belong to their conversation.
    pub fn unsaved(&self, cx: &App) -> bool {
        let mut tabs = self.open_tabs().into_iter();
        tabs.any(|(_, tab)| self.unsaved_in(tab, cx))
    }

    /// Whether the tab has work that it can't hand to another window. See
    /// [`features::Screen::draft`].
    pub(crate) fn stuck_in(&self, tab: Tab, cx: &App) -> bool {
        self.unsaved_in(tab, cx) && !self.form(tab, cx).is_some_and(|form| form.unfinished())
    }

    /// Whether any tab has work that the next window couldn't go on with.
    pub fn stuck(&self, cx: &App) -> bool {
        let mut tabs = self.open_tabs().into_iter();
        tabs.any(|(_, tab)| self.stuck_in(tab, cx))
    }

    /// Everything that [`Self::unsaved`] is about. Without `stuck`, only what the
    /// next window can go on with: whoever closed this one agreed to lose the
    /// rest.
    pub fn work(&self, stuck: bool, cx: &App) -> Vec<Work> {
        let tabs = self.open_tabs().into_iter();
        let unsaved = tabs
            .filter(|(_, tab)| self.unsaved_in(*tab, cx) && (stuck || !self.stuck_in(*tab, cx)));
        unsaved
            .map(|(server, tab)| self.work_in(server, tab, cx))
            .collect()
    }

    /// What a tab holds now, also if it is nothing.
    pub(crate) fn work_in(&self, server: usize, tab: Tab, cx: &App) -> Work {
        let mut revision = DefaultHasher::new();
        self.form(tab, cx).hash(&mut revision);
        let screen = self.views.screens.get(&tab);
        screen.map(|screen| screen.revision(cx)).hash(&mut revision);
        Work {
            server,
            tab,
            route: self.views.routes[&tab],
            mount: self.views.mounts.get(&tab).copied(),
            revision: revision.finish(),
        }
    }

    /// Changes with what [`Self::unsent`] is about.
    pub fn unsent_mark(&self) -> u64 {
        let drafts = self.views.drafts.iter();
        let mut drafts: Vec<_> = drafts.filter(|it| !it.1.trim().is_empty()).collect();
        drafts.sort_by_key(|((server, route), _)| (*server, route.0));
        let mut mark = DefaultHasher::new();
        drafts.hash(&mut mark);
        mark.finish()
    }

    /// Whether a message is written and not sent, on any server. Windows share
    /// these, so only the end of the app loses them.
    pub fn unsent(&self) -> bool {
        let mut drafts = self.views.drafts.values();
        drafts.any(|draft| !draft.trim().is_empty())
    }

    /// Whether closing the tab loses work that is nowhere else.
    pub(crate) fn unsaved_in(&self, tab: Tab, cx: &App) -> bool {
        if self.views.screens.contains_key(&tab) {
            return self.screen_unsaved(tab, cx);
        }
        self.form(tab, cx).is_some_and(|form| form.unfinished())
    }

    /// Whether the tab loses work when it moves on. Message edits stay with
    /// their conversation. What a registered feature's screen holds goes with
    /// the screen.
    pub(super) fn screen_unsaved(&self, tab: Tab, cx: &App) -> bool {
        let screen = self.views.screens.get(&tab);
        screen.is_some_and(|screen| screen.unsaved(cx))
    }

    /// Whether the screen may go now. If not, the reader is asked, and the
    /// answer goes on from there.
    pub(super) fn may_leave(
        &mut self,
        leaving: Leaving,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (tab, unsaved) = match leaving {
            Leaving::Close(tab) => (tab, self.unsaved_in(tab, cx)),
            Leaving::Go(tab, _) => (tab, self.screen_unsaved(tab, cx)),
        };
        if unsaved && !std::mem::replace(&mut self.asking, true) {
            // First, so that the focus ends up on the question.
            self.command(Command::Activate(tab), w, cx);
            self.ask_to_discard(leaving, w, cx);
        }
        !unsaved
    }

    fn ask_to_discard(&mut self, leaving: Leaving, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [
            PromptButton::cancel("Keep editing"),
            PromptButton::new("Discard"),
        ];
        let answer = w.prompt(
            PromptLevel::Warning,
            "Discard your changes?",
            Some("What you wrote in this tab hasn’t been saved."),
            &answers,
            cx,
        );
        cx.spawn_in(w, async move |shell, cx| {
            let discard = matches!(answer.await, Ok(1));
            let _ = shell.update_in(cx, |shell, w, cx| {
                shell.asking = false;
                if discard {
                    shell.leave(leaving, w, cx);
                }
            });
        })
        .detach();
    }

    /// The tab can have closed or moved while the question was open.
    fn leave(&mut self, leaving: Leaving, w: &mut Window, cx: &mut Context<Self>) {
        let (Leaving::Close(tab) | Leaving::Go(tab, _)) = leaving;
        if self.detached || self.workspace.root().owner(tab).is_none() {
            return;
        }
        match leaving {
            Leaving::Close(_) => self.command(Command::Discard(tab), w, cx),
            Leaving::Go(_, forward) => self.go(tab, forward, w, cx),
        }
    }
}

#[cfg(test)]
mod tests;
