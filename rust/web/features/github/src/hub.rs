//! What every page of GitHub shares: the queue, the repositories, and comments on their way.
//! It lives as long as the page.
use crate::{
    going::{Going, change},
    list::get,
};
use aulora_api::{
    Code, Failure, Id,
    connections::Service,
    github::{
        GetQueue, GetSent, Installation, Installations, Page, Queue, Repositories, Repository, Sent,
    },
};
use aulora_client_connections::github::{Pages, UNSURE};
use aulora_web_connections::{hides, links, page_owner};
use aulora_web_identity::End;
use aulora_web_shell::{Draft, Shell, Storing};
use aulora_web_workspace::{MISSED, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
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
    /// Why some of these couldn't be read, and which: each by what `busy` calls it, with its page.
    pub problem: RwSignal<Option<String>>,
    lost: StoredValue<BTreeMap<u64, u32>>,
    /// Changes whenever the lists of owners and repositories begin anew. What was asked before that
    /// has nothing to say any more, and nobody waits for it.
    directory: StoredValue<u32>,
    /// Comments that GitHub may still refuse, and those that it did.
    pub going: RwSignal<Vec<Going>>,
    /// What came of a comment, by its name here.
    pub sent: RwSignal<Option<(Id, Sent)>>,
    /// Comments that a view waits for.
    waits: StoredValue<BTreeSet<Id>>,
    /// Comments that this browser doesn't have for certain yet, so none of them may leave, and
    /// whether that takes long. They stay here with another connection to GitHub, too.
    storing: RwSignal<BTreeMap<Id, bool>>,
    /// Comments that wait for the server's answer.
    leaving: StoredValue<BTreeSet<Id>>,
    /// Somebody looks again in a moment, and how often that was so.
    sleeps: StoredValue<bool>,
    tries: StoredValue<u32>,
    /// Changes with the account, so that a late answer isn't used for another.
    round: StoredValue<u32>,
    /// Counts the questions about the queue. An answer to an older one comes too late.
    queue_asked: StoredValue<u32>,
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
            lost: StoredValue::new(BTreeMap::new()),
            directory: StoredValue::new(0),
            going: RwSignal::new(vec![]),
            sent: RwSignal::new(None),
            waits: StoredValue::new(BTreeSet::new()),
            storing: RwSignal::new(BTreeMap::new()),
            leaving: StoredValue::new(BTreeSet::new()),
            sleeps: StoredValue::new(false),
            tries: StoredValue::new(0),
            round: StoredValue::new(0),
            queue_asked: StoredValue::new(0),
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
                    hub.tries.set_value(0);
                    hub.look_at(id);
                }
            }
            MISSED if links().grant_untracked(Service::Github).is_some() => {
                hub.refresh();
                hub.follow();
            }
            _ => {}
        });
        hub
    }

    fn clear(self) {
        self.round.update_value(|round| *round += 1);
        self.leaving.set_value(BTreeSet::new());
        self.queue.set(None);
        self.queue_problem.set(None);
        self.install.set(None);
        self.begin_anew();
        self.problem.set(None);
        self.going.set(vec![]);
    }

    /// Nothing of the owners and their repositories is here any more, nor on its way.
    fn begin_anew(self) {
        self.directory.update_value(|directory| *directory += 1);
        self.owners.set(Pages::default());
        self.repositories.set(BTreeMap::new());
        self.busy.set(BTreeSet::new());
        self.lost.set_value(BTreeMap::new());
    }

    /// Reads the queue again from the server, which follows GitHub by itself.
    pub fn refresh(self) {
        self.queue_asked.update_value(|asked| *asked += 1);
        let turn = move || (self.round.get_value(), self.queue_asked.get_value());
        let own = turn();
        spawn_local(async move {
            let found = self.shell.http().ask(&GetQueue {}).await;
            if turn() != own {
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
        (new == Some(true)).then(|| self.directory.get_value())
    }

    /// False if the answer is for somebody else, or for a list that has begun anew since.
    fn end(self, what: u64, directory: u32) -> bool {
        let same = self.directory.get_value() == directory;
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

    /// This page didn't come. If nothing is here any more, it begins anew.
    fn failed(self, what: u64, page: u32, failure: Failure) {
        let page = if hides(&failure) { 1 } else { page };
        self.lost.update_value(|lost| {
            lost.insert(what, page);
        });
        self.problem.set(Some(failure.message));
    }

    /// Whether [`Hub::retry`] asks for more owners. Read it after [`Hub::problem`].
    pub fn misses_owners(self) -> bool {
        self.lost.with_value(|lost| lost.contains_key(&OWNERS))
    }

    /// It is here.
    fn came(self, what: u64) {
        self.lost.update_value(|lost| {
            lost.remove(&what);
        });
        if self.lost.with_value(BTreeMap::is_empty) {
            self.problem.set(None);
        }
    }

    /// Asks again for everything that didn't come.
    pub fn retry(self) {
        for (what, page) in self.lost.get_value() {
            match what {
                OWNERS => self.load_owners(page),
                installation => self.load(installation, page),
            }
        }
    }

    pub fn load_owners(self, page: u32) {
        let Some(directory) = self.begin(OWNERS) else {
            return;
        };
        spawn_local(async move {
            let found = get(self.shell, &Installations { page }).await;
            if !self.end(OWNERS, directory) {
                return;
            }
            let found = match found {
                Ok(found) => found,
                Err(failure) => {
                    if hides(&failure) {
                        self.begin_anew();
                    }
                    return self.failed(OWNERS, page, failure);
                }
            };
            self.install.set(found.install_url);
            let new: Vec<u64> = found.items.iter().map(|one| one.id).collect();
            let (items, more) = (found.items, found.more);
            let mut is_taken = false;
            self.owners.update(|owners| {
                is_taken = owners.take(page, Page { items, more });
            });
            // The list has gone on since, and it says by itself what is missing.
            if !is_taken {
                return;
            }
            self.came(OWNERS);
            for owner in new {
                self.load(owner, 1);
            }
        });
    }

    pub fn load(self, installation: u64, page: u32) {
        let Some(directory) = self.begin(installation) else {
            return;
        };
        spawn_local(async move {
            let fetch = Repositories { installation, page };
            let found = get(self.shell, &fetch).await;
            if !self.end(installation, directory) {
                return;
            }
            match found {
                Ok(found) => {
                    let mut is_taken = false;
                    self.repositories.update(|all| {
                        is_taken = all.entry(installation).or_default().take(page, found);
                    });
                    if is_taken {
                        self.came(installation);
                    }
                }
                Err(failure) => {
                    if hides(&failure) {
                        self.repositories.update(|all| {
                            all.remove(&installation);
                        });
                    }
                    self.failed(installation, page, failure);
                }
            }
        });
    }

    /// What this browser kept before the page was loaded.
    fn recall(self) {
        change(self.shell, self.going, None, &|_| {});
        self.follow();
    }

    /// Goes on with everything that has no end yet.
    fn follow(self) {
        for one in self.going.get_untracked() {
            match one.sent {
                _ if one.refused.is_some() => {}
                Some(id) => self.look_at(id),
                None => self.leave(one),
            }
        }
    }

    /// Takes the words of a draft to send them. Then [`Hub::send`] does that. If this is nothing, the
    /// words are still the view's, and nothing of them is ever sent.
    pub fn take(self, one: &Going, draft: Draft) -> Option<Storing> {
        Storing::now(self.shell)?;
        self.storing.update(|storing| {
            storing.insert(one.id.clone(), false);
        });
        let add = |all: &mut Vec<Going>| all.push(one.clone());
        if change(self.shell, self.going, Some(draft), &add) {
            return Storing::now(self.shell);
        }
        self.storing.update(|storing| {
            storing.remove(&one.id);
        });
        None
    }

    /// Sends what was taken, for a view that says by itself what came of it. This ends when it leaves.
    ///
    /// Nothing leaves before this browser has it. Otherwise nobody would know after a crash that
    /// it was sent, and somebody would send it twice. For as long as nobody knows whether this browser
    /// has it, nobody takes it back either: the next start can find it, and sends it.
    pub async fn send(self, one: Going, stored: Storing) {
        let (id, round) = (one.id.clone(), self.round.get_value());
        let user = self.shell.user().get_untracked();
        if !stored.is_quick().await {
            self.storing.update(|storing| {
                storing.insert(id.clone(), true);
            });
            stored.ends().await;
        }
        self.storing.update(|storing| {
            storing.remove(&id);
        });
        // Somebody else is here now. What is stored goes on when they are back.
        if self.shell.user().get_untracked() != user {
            return;
        }
        self.waits.update_value(|waits| {
            waits.insert(id);
        });
        if self.round.get_value() == round {
            self.leave(one);
        } else {
            // There is another connection to GitHub since, or none.
            self.follow();
        }
    }

    /// Whether this browser can't store it for now, so that it waits. Tracks it.
    pub fn is_stuck(self, id: &Id) -> bool {
        self.storing
            .with(|storing| storing.get(id).is_some_and(|is_long| *is_long))
    }

    /// Its words are somewhere else now, or nobody wants them any more.
    pub fn forget(self, id: &Id) {
        change(self.shell, self.going, None, &|all| {
            all.retain(|one| one.id != *id)
        });
    }

    fn mark(self, id: &Id, how: &dyn Fn(&mut Going)) {
        change(self.shell, self.going, None, &|all| {
            all.iter_mut().filter(|one| one.id == *id).for_each(how);
        });
    }

    /// Gives it to the server, also after the page was loaded again. The server takes the same one
    /// only once. This browser has it by then: see [`Hub::send`].
    fn leave(self, one: Going) {
        let (id, round) = (one.id, self.round.get_value());
        if self
            .storing
            .with_untracked(|storing| storing.contains_key(&id))
        {
            return;
        }
        let Some(once) = one.once else {
            return self.ended(&id, Sent::Unsure);
        };
        if once.is_old(self.shell) {
            return self.ended(&id, Sent::Unsure);
        }
        let mut is_new = false;
        self.leaving
            .update_value(|leaving| is_new = leaving.insert(id.clone()));
        if !is_new {
            return;
        }
        spawn_local(async move {
            let end = once.run(self.shell).await;
            // The next round goes on with it.
            if self.round.get_value() != round {
                return;
            }
            self.leaving.update_value(|leaving| {
                leaving.remove(&id);
            });
            match end {
                End::Done(output) => match aulora_api::read::<Id>(&output) {
                    Some(sent) => {
                        self.mark(&id, &|one| {
                            one.once = None;
                            one.sent = Some(sent.clone());
                        });
                        self.look_at(sent);
                    }
                    None => self.ended(&id, Sent::Unsure),
                },
                End::Refused(message) => self.ended(&id, Sent::Failed { message }),
                End::Unclear => self.later(),
            }
        });
    }

    /// Looks again in a moment, and each time a bit later. Not every end is heard, and a question
    /// can fail.
    fn later(self) {
        if self.sleeps.get_value() {
            return;
        }
        self.sleeps.set_value(true);
        let tries = self.tries.get_value();
        self.tries.set_value(tries + 1);
        let pause = (3_u64 << tries.min(7)).min(300);
        let again = move || {
            self.sleeps.set_value(false);
            self.follow();
        };
        set_timeout(again, Duration::from_secs(pause));
    }

    fn look_at(self, sent: Id) {
        let round = self.round.get_value();
        spawn_local(async move {
            let question = GetSent { id: sent.clone() };
            let found = self.shell.http().ask(&question).await;
            if self.round.get_value() != round {
                return;
            }
            let known = self.going.with_untracked(|all| {
                let own = all.iter().find(|one| one.sent.as_ref() == Some(&sent));
                own.map(|one| one.id.clone())
            });
            let found = match found {
                Ok(Sent::Sending) if known.is_some() => return self.later(),
                Ok(Sent::Sending) => return,
                Ok(found) => found,
                // The server forgets them after a while.
                Err(failure) if known.is_some() && failure.code == Code::NotFound => Sent::Unsure,
                Err(_) if known.is_some() => return self.later(),
                Err(_) => return,
            };
            // Without a name here it was written in another tab.
            self.ended(&known.unwrap_or(sent), found);
        });
    }

    fn ended(self, id: &Id, found: Sent) {
        let why = match &found {
            Sent::Failed { message } => Some(message.clone()),
            Sent::Unsure => Some(UNSURE.to_owned()),
            Sent::Sending | Sent::Sent { .. } => None,
        };
        let known = self
            .going
            .with_untracked(|all| all.iter().any(|one| one.id == *id));
        if known && why.is_some() {
            self.mark(id, &|one| {
                one.once = None;
                one.refused.clone_from(&why);
            });
        } else if known {
            self.forget(id);
        }
        let mut own = false;
        self.waits.update_value(|waits| own = waits.remove(id));
        if own {
            self.sent.set(Some((id.clone(), found)));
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
    }
}
