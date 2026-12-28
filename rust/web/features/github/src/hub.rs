//! What every page of GitHub shares: the queue, the repositories, and comments on their way.
//! It lives as long as the page.
use crate::{
    going::{Going, change},
    list::get,
};
use aulora_api::{
    Code, Id,
    connections::Service,
    github::{
        GetQueue, GetSent, Installation, Installations, Page, Queue, Repositories, Repository, Sent,
    },
};
use aulora_client_connections::github::{Pages, UNSURE};
use aulora_web_connections::{hides, links, page_owner};
use aulora_web_shell::Shell;
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

/// No installation has this ID, so it stands for the list of installations.
const OWNERS: u64 = 0;

#[derive(Clone, Copy)]
pub struct Hub {
    pub shell: Shell,
    pub queue: RwSignal<Option<Queue>>,
    pub queue_problem: RwSignal<Option<String>>,
    pub owners: RwSignal<Pages<Installation>>,
    /// Where someone selects more repositories.
    pub install: RwSignal<Option<String>>,
    /// By the ID of their installation.
    pub repositories: RwSignal<BTreeMap<u64, Pages<Repository>>>,
    busy: RwSignal<BTreeSet<u64>>,
    pub problem: RwSignal<Option<String>>,
    /// Comments that GitHub may still refuse, and those that it did.
    pub going: RwSignal<Vec<Going>>,
    /// What came of a comment, by the ID that the server gave it.
    pub sent: RwSignal<Option<(Id, Sent)>>,
    /// Comments that a view waits for.
    waits: StoredValue<BTreeSet<Id>>,
    /// Changes with the account, so that a late answer isn't used for another.
    round: StoredValue<u32>,
}

thread_local! {
    static HUB: Cell<Option<Hub>> = const { Cell::new(None) };
}

pub fn hub() -> Hub {
    if let Some(hub) = HUB.get() {
        return hub;
    }
    let (shell, owner) = page_owner();
    let hub = owner.with(|| Hub::new(shell));
    HUB.set(Some(hub));
    hub
}

impl Hub {
    fn new(shell: Shell) -> Self {
        let hub = Self {
            shell,
            queue: RwSignal::new(None),
            queue_problem: RwSignal::new(None),
            owners: RwSignal::new(Pages::default()),
            install: RwSignal::new(None),
            repositories: RwSignal::new(BTreeMap::new()),
            busy: RwSignal::new(BTreeSet::new()),
            problem: RwSignal::new(None),
            going: RwSignal::new(vec![]),
            sent: RwSignal::new(None),
            waits: StoredValue::new(BTreeSet::new()),
            round: StoredValue::new(0),
        };
        let grant = Memo::new(move |_| links().grant(Service::Github));
        Effect::new(move |_| {
            hub.clear();
            if grant.with(Option::is_some) {
                hub.refresh();
                hub.load_owners(1);
                hub.recall();
            }
        });
        workspace().hear(move |kind, data| match kind {
            "github.queue" => hub.refresh(),
            "github.comment" => {
                if let Some(id) = data["id"].as_str().and_then(Id::new) {
                    hub.look_at(id);
                }
            }
            _ => {}
        });
        hub
    }

    fn clear(self) {
        self.round.update_value(|round| *round += 1);
        self.queue.set(None);
        self.queue_problem.set(None);
        self.owners.set(Pages::default());
        self.install.set(None);
        self.repositories.set(BTreeMap::new());
        self.busy.set(BTreeSet::new());
        self.problem.set(None);
        self.going.set(vec![]);
    }

    /// Reads the queue again from the server, which follows GitHub by itself.
    pub fn refresh(self) {
        let round = self.round.get_value();
        spawn_local(async move {
            let found = self.shell.http().ask(&GetQueue {}).await;
            if self.round.get_value() != round {
                return;
            }
            match found {
                Ok(found) => {
                    self.queue_problem.set(None);
                    self.queue.set(Some(found));
                }
                Err(failure) => {
                    if hides(&failure) {
                        self.queue.set(None);
                    }
                    self.queue_problem.set(Some(failure.message));
                }
            }
        });
    }

    fn begin(self, what: u64) -> Option<u32> {
        let new = self.busy.try_update(|busy| busy.insert(what));
        (new == Some(true)).then(|| self.round.get_value())
    }

    /// False if the answer is for somebody else.
    fn end(self, what: u64, round: u32) -> bool {
        let same = self.round.get_value() == round;
        if same {
            self.busy.update(|busy| {
                busy.remove(&what);
            });
        }
        same
    }

    pub fn is_busy(self, what: Option<u64>) -> bool {
        self.busy
            .with(|busy| busy.contains(&what.unwrap_or(OWNERS)))
    }

    pub fn load_owners(self, page: u32) {
        let Some(round) = self.begin(OWNERS) else {
            return;
        };
        self.problem.set(None);
        spawn_local(async move {
            let found = get(self.shell, &Installations { page }).await;
            if !self.end(OWNERS, round) {
                return;
            }
            let found = match found {
                Ok(found) => found,
                Err(failure) => {
                    if hides(&failure) {
                        self.owners.set(Pages::default());
                        self.repositories.set(BTreeMap::new());
                    }
                    return self.problem.set(Some(failure.message));
                }
            };
            self.install.set(found.install_url);
            let new: Vec<u64> = found.items.iter().map(|one| one.id).collect();
            let (items, more) = (found.items, found.more);
            self.owners.update(|owners| {
                owners.take(page, Page { items, more });
            });
            for owner in new {
                self.load(owner, 1);
            }
        });
    }

    pub fn load(self, installation: u64, page: u32) {
        let Some(round) = self.begin(installation) else {
            return;
        };
        spawn_local(async move {
            let fetch = Repositories { installation, page };
            let found = get(self.shell, &fetch).await;
            if !self.end(installation, round) {
                return;
            }
            match found {
                Ok(found) => self.repositories.update(|all| {
                    all.entry(installation).or_default().take(page, found);
                }),
                Err(failure) => {
                    if hides(&failure) {
                        self.repositories.update(|all| {
                            all.remove(&installation);
                        });
                    }
                    self.problem.set(Some(failure.message));
                }
            }
        });
    }

    /// What this browser kept before the page was loaded.
    fn recall(self) {
        change(self.shell, self.going, &|_| {});
        for one in self.going.get_untracked() {
            if one.refused.is_none() {
                self.look_at(one.id);
            }
        }
    }

    /// A view has sent this, and says by itself what came of it.
    pub fn wait_for(self, one: Going) {
        let id = one.id.clone();
        self.waits.update_value(|waits| {
            waits.insert(id.clone());
        });
        change(self.shell, self.going, &|all| all.push(one.clone()));
        self.look_at(id);
    }

    /// Its words are somewhere else now, or nobody wants them any more.
    pub fn forget(self, id: &Id) {
        change(self.shell, self.going, &|all| {
            all.retain(|one| one.id != *id)
        });
    }

    fn look_at(self, id: Id) {
        let round = self.round.get_value();
        spawn_local(async move {
            let question = GetSent { id: id.clone() };
            let found = self.shell.http().ask(&question).await;
            if self.round.get_value() != round {
                return;
            }
            let known = self
                .going
                .with_untracked(|all| all.iter().any(|one| one.id == id));
            let found = match found {
                Ok(Sent::Sending) => return,
                Ok(found) => found,
                // The server forgets them after a while.
                Err(failure) if known && failure.code == Code::NotFound => Sent::Unsure,
                Err(_) => return,
            };
            let why = match &found {
                Sent::Failed { message } => Some(message.clone()),
                Sent::Unsure => Some(UNSURE.to_owned()),
                Sent::Sending | Sent::Sent { .. } => None,
            };
            if known && why.is_some() {
                change(self.shell, self.going, &|all| {
                    for one in all.iter_mut().filter(|one| one.id == id) {
                        one.refused.clone_from(&why);
                    }
                });
            } else if known {
                self.forget(&id);
            }
            let mut own = false;
            self.waits.update_value(|waits| own = waits.remove(&id));
            if own {
                self.sent.set(Some((id, found)));
                return;
            }
            // Its page was closed meanwhile, or it was written in another tab.
            match found {
                Sent::Failed { message } => self
                    .shell
                    .tell(format!("Your comment on GitHub wasn’t sent. {message}")),
                Sent::Unsure => self.shell.tell(UNSURE),
                Sent::Sending | Sent::Sent { .. } => {}
            }
        });
    }
}
