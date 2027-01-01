//! What GitHub has for the person. Nothing of it stays on the device but the queue, because
//! the server doesn't keep it either.

use aulora_api::{
    Failure, Id,
    github::{
        Comment, Comments, Detail, File, Files, Filter, GetItem, GetQueue, Installation,
        InstallationPage, Installations, Item, Items, Kind, Page, Queue, Repositories, Repository,
        Review, ReviewComment, ReviewComments, Reviews,
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    Ctx, Part,
    cabinet::{Came, Job},
    loaded::{List, Loaded, Recent, parse},
};

const QUEUE: &str = "connections.github.queue";

/// One list of issues or pull requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub repository: String,
    pub kind: Kind,
    pub filter: Filter,
}

/// One issue or pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub repository: String,
    pub kind: Kind,
    pub number: u64,
}

/// Everything about one issue or pull request, as far as someone has looked at it.
#[derive(Debug, Default)]
pub struct Thread {
    pub detail: Loaded<Detail>,
    pub comments: List<Comment>,
    /// They are read again from the first page up to this one.
    again: Option<u32>,
    /// The rest only for a pull request.
    pub reviews: List<Review>,
    pub lines: List<ReviewComment>,
    /// After [`Services::open_files`](crate::Services::open_files).
    pub files: List<File>,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    /// Of another connection, it is somebody else's.
    connection: Id,
    at: i64,
    queue: Queue,
}

/// How much of a page is looked at again.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Look {
    /// What is older than a minute.
    Old,
    /// All of it, because the person wants that.
    Again,
}

impl Look {
    fn wants(self, old: bool, loading: bool) -> bool {
        old || (self == Self::Again && !loading)
    }
}

#[derive(Default)]
pub struct GitHub {
    connection: Option<Id>,
    /// Whether the server or this device has said which one that is.
    known: bool,
    queue: Loaded<Queue>,
    owners: List<Installation>,
    install: Option<String>,
    repositories: Recent<u64, List<Repository>>,
    items: Recent<Shown, List<Item>>,
    threads: Recent<Subject, Thread>,
}

impl GitHub {
    /// What waits for the person.
    pub fn queue(&self) -> &Loaded<Queue> {
        &self.queue
    }

    /// The people and organizations whose repositories can be seen.
    pub fn owners(&self) -> &List<Installation> {
        &self.owners
    }

    /// The page at GitHub where someone selects more repositories.
    pub fn install_url(&self) -> Option<&str> {
        self.install.as_deref()
    }

    pub fn repositories(&self, owner: u64) -> Option<&List<Repository>> {
        self.repositories.get(&owner)
    }

    pub fn items(&self, shown: &Shown) -> Option<&List<Item>> {
        self.items.get(shown)
    }

    pub fn thread(&self, subject: &Subject) -> Option<&Thread> {
        self.threads.get(subject)
    }

    /// Takes the connection that is in use now. Whatever came through another one goes.
    pub(crate) fn whose(&mut self, ctx: &mut Ctx<'_>, connection: Option<&Id>) {
        if self.known && self.connection.as_ref() == connection {
            return;
        }
        let had = self.connection.is_some();
        *self = Self {
            connection: connection.cloned(),
            known: true,
            ..Self::default()
        };
        match connection {
            Some(_) if !had => ctx.step.jobs.push(Job::read(QUEUE)),
            _ => self.forget(ctx),
        }
        if connection.is_some() {
            self.refresh(ctx);
        }
        ctx.changed(Part::GitHub);
    }

    fn forget(&self, ctx: &mut Ctx<'_>) {
        ctx.step.jobs.push(Job::write(QUEUE, String::new()));
    }

    /// Reads the queue again from the server, which follows GitHub by itself.
    pub(crate) fn refresh(&mut self, ctx: &mut Ctx<'_>) {
        if self.connection.is_some() {
            let ticket = ctx.ask(&GetQueue {});
            self.queue.asks(ticket);
        }
    }

    /// The connection is there again: what couldn't be read is asked for once more.
    pub(crate) fn online(&mut self, ctx: &mut Ctx<'_>) {
        self.refresh(ctx);
        if self.owners.problem().is_some() {
            self.open_owners(ctx, Look::Old);
        }
        for owner in self.repositories.keys() {
            self.open_repositories(ctx, owner, Look::Old);
        }
        for shown in self.items.keys() {
            self.open_items(ctx, &shown, Look::Old);
        }
        for subject in self.threads.keys() {
            self.open_thread(ctx, &subject, Look::Old);
        }
    }

    pub(crate) fn open_owners(&mut self, ctx: &mut Ctx<'_>, look: Look) {
        let owners = &mut self.owners;
        let wants = look.wants(owners.is_old(ctx.server), owners.is_loading());
        if self.connection.is_some() && wants {
            owners.asks(1, ctx.read(&Installations { page: 1 }));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn more_owners(&mut self, ctx: &mut Ctx<'_>) {
        if let Some(page) = self.owners.more() {
            self.owners.asks(page, ctx.read(&Installations { page }));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn open_repositories(&mut self, ctx: &mut Ctx<'_>, owner: u64, look: Look) {
        if self.connection.is_none() {
            return;
        }
        let list = self.repositories.open(&owner);
        if look.wants(list.is_old(ctx.server), list.is_loading()) {
            list.asks(1, ctx.read(&page_of(owner, 1)));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn more_repositories(&mut self, ctx: &mut Ctx<'_>, owner: u64) {
        let list = self.repositories.open(&owner);
        if let Some(page) = list.more() {
            list.asks(page, ctx.read(&page_of(owner, page)));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn open_items(&mut self, ctx: &mut Ctx<'_>, shown: &Shown, look: Look) {
        if self.connection.is_none() {
            return;
        }
        let list = self.items.open(shown);
        if look.wants(list.is_old(ctx.server), list.is_loading()) {
            list.asks(1, ctx.read(&items_of(shown, 1)));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn more_items(&mut self, ctx: &mut Ctx<'_>, shown: &Shown) {
        let list = self.items.open(shown);
        if let Some(page) = list.more() {
            list.asks(page, ctx.read(&items_of(shown, page)));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn open_thread(&mut self, ctx: &mut Ctx<'_>, subject: &Subject, look: Look) {
        if self.connection.is_none() {
            return;
        }
        let thread = self.threads.open(subject);
        let (repository, number) = (&subject.repository, subject.number);
        let now = ctx.server;
        if look.wants(thread.detail.is_old(now), thread.detail.is_loading()) {
            let ticket = ctx.read(&GetItem {
                repository: repository.clone(),
                kind: subject.kind,
                number,
            });
            thread.detail.asks(ticket);
        }
        if look.wants(thread.comments.is_old(now), thread.comments.is_loading()) {
            let ticket = ctx.read(&comments_of(subject, 1));
            thread.comments.asks(1, ticket);
        }
        if subject.kind == Kind::Pull {
            if look.wants(thread.reviews.is_old(now), thread.reviews.is_loading()) {
                let ticket = ctx.read(&reviews_of(subject, 1));
                thread.reviews.asks(1, ticket);
            }
            if look.wants(thread.lines.is_old(now), thread.lines.is_loading()) {
                let ticket = ctx.read(&lines_of(subject, 1));
                thread.lines.asks(1, ticket);
            }
            // Only if someone has opened them, because they can be large.
            let opened = thread.files.at().is_some() || thread.files.problem().is_some();
            if opened && look.wants(thread.files.is_old(now), thread.files.is_loading()) {
                let ticket = ctx.read(&files_of(subject, 1));
                thread.files.asks(1, ticket);
            }
        }
        ctx.changed(Part::GitHub);
    }

    pub(crate) fn open_files(&mut self, ctx: &mut Ctx<'_>, subject: &Subject) {
        if self.connection.is_none() || subject.kind != Kind::Pull {
            return;
        }
        let files = &mut self.threads.open(subject).files;
        if files.is_old(ctx.server) {
            files.asks(1, ctx.read(&files_of(subject, 1)));
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn more_files(&mut self, ctx: &mut Ctx<'_>, subject: &Subject) {
        let files = &mut self.threads.open(subject).files;
        if let Some(page) = files.more() {
            files.asks(page, ctx.read(&files_of(subject, page)));
            ctx.changed(Part::GitHub);
        }
    }

    /// The next page of everything that was said, because it is shown as one conversation.
    pub(crate) fn more_talk(&mut self, ctx: &mut Ctx<'_>, subject: &Subject) {
        let thread = self.threads.open(subject);
        if let Some(page) = thread.comments.more() {
            let ticket = ctx.read(&comments_of(subject, page));
            thread.comments.asks(page, ticket);
        }
        if subject.kind == Kind::Pull {
            if let Some(page) = thread.reviews.more() {
                let ticket = ctx.read(&reviews_of(subject, page));
                thread.reviews.asks(page, ticket);
            }
            if let Some(page) = thread.lines.more() {
                let ticket = ctx.read(&lines_of(subject, page));
                thread.lines.asks(page, ticket);
            }
        }
        ctx.changed(Part::GitHub);
    }

    /// A comment has arrived at GitHub, so the end of that conversation is another one. Whatever
    /// somebody has removed since moves all that comes after it, so every page that is here is read
    /// again.
    pub(crate) fn commented(&mut self, ctx: &mut Ctx<'_>, repository: &str, number: u64) {
        for subject in self.threads.keys() {
            let same = subject.repository.eq_ignore_ascii_case(repository);
            if !same || subject.number != number {
                continue;
            }
            let Some(thread) = self.threads.get_mut(&subject) else {
                continue;
            };
            // The pages before the end can be on their way because of another one.
            let end = thread.comments.pages().end().or(thread.again);
            if let Some(end) = end {
                thread.again = Some(end);
                thread.comments.asks(1, ctx.read(&comments_of(&subject, 1)));
            }
        }
    }

    /// The next page of those that are read again.
    fn read_on(&mut self, ctx: &mut Ctx<'_>) {
        for subject in self.threads.keys() {
            let Some(thread) = self.threads.get_mut(&subject) else {
                continue;
            };
            let (Some(end), false) = (thread.again, thread.comments.is_loading()) else {
                continue;
            };
            let next = thread.comments.more().filter(|page| *page <= end);
            match next.filter(|_| thread.comments.problem().is_none()) {
                Some(page) => {
                    let ticket = ctx.read(&comments_of(&subject, page));
                    thread.comments.asks(page, ticket);
                }
                None => thread.again = None,
            }
        }
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        let now = ctx.server;
        let mine = if self.queue.answered(ticket, answer, now) {
            self.keep(ctx);
            true
        } else if self.owners.waits_for(ticket) {
            let page = parse::<InstallationPage>(answer).map(|page| {
                self.install = page.install_url;
                Page {
                    items: page.items,
                    more: page.more,
                }
            });
            self.owners.take(ticket, page, now)
        } else {
            let mut threads = self.threads.all_mut();
            threads.any(|thread| {
                thread.detail.answered(ticket, answer, now)
                    || thread.comments.answered(ticket, answer, now)
                    || thread.reviews.answered(ticket, answer, now)
                    || thread.lines.answered(ticket, answer, now)
                    || thread.files.answered(ticket, answer, now)
            }) || {
                let mut lists = self.items.all_mut();
                lists.any(|list| list.answered(ticket, answer, now))
            } || {
                let mut lists = self.repositories.all_mut();
                lists.any(|list| list.answered(ticket, answer, now))
            }
        };
        if mine {
            self.read_on(ctx);
            ctx.changed(Part::GitHub);
        }
        mine
    }

    fn keep(&self, ctx: &mut Ctx<'_>) {
        let (Some(queue), Some(at)) = (self.queue.get(), self.queue.at()) else {
            // The person may no longer see it.
            self.forget(ctx);
            return;
        };
        if let Some(connection) = &self.connection {
            let kept = Kept {
                connection: connection.clone(),
                at,
                queue: queue.clone(),
            };
            let text = serde_json::to_string(&kept).unwrap_or_default();
            ctx.step.jobs.push(Job::write(QUEUE, text));
        }
    }

    pub(crate) fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: &Came) {
        if let Came::Found(text) = came
            && slot == QUEUE
            && let Ok(kept) = serde_json::from_str::<Kept>(text)
            && Some(&kept.connection) == self.connection.as_ref()
        {
            self.queue.recall(kept.queue, kept.at);
            ctx.changed(Part::GitHub);
        }
    }
}

fn page_of(installation: u64, page: u32) -> Repositories {
    Repositories { installation, page }
}

fn items_of(shown: &Shown, page: u32) -> Items {
    Items {
        repository: shown.repository.clone(),
        kind: shown.kind,
        filter: shown.filter,
        page,
    }
}

fn comments_of(subject: &Subject, page: u32) -> Comments {
    Comments {
        repository: subject.repository.clone(),
        number: subject.number,
        page,
    }
}

fn reviews_of(subject: &Subject, page: u32) -> Reviews {
    Reviews {
        repository: subject.repository.clone(),
        number: subject.number,
        page,
    }
}

fn lines_of(subject: &Subject, page: u32) -> ReviewComments {
    ReviewComments {
        repository: subject.repository.clone(),
        number: subject.number,
        page,
    }
}

fn files_of(subject: &Subject, page: u32) -> Files {
    Files {
        repository: subject.repository.clone(),
        number: subject.number,
        page,
    }
}
