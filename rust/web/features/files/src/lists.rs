//! One list of files as this page has it, kept up to date.
use crate::may_see;
use aulora_api::{
    Code, Id,
    files::{File, List, Open, Page, Shelf},
    read,
};
use aulora_client_files::shelf::{Ask, Files, stream};
use aulora_web_client::{Link, StreamUpdate, Subscription};
use aulora_web_shell::{Shell, again, pause};
use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use std::time::Duration;

const AGAIN: Duration = Duration::from_secs(5);
/// Nothing says when a file in some channel changes, so this list is read again.
const RECENT: Duration = Duration::from_secs(60);

/// What the event `file` says.
#[derive(Deserialize)]
struct News {
    file: Id,
}

/// The list that is open. It lives as long as its view.
#[derive(Clone, Copy)]
pub struct Lists {
    pub shell: Shell,
    pub shelf: RwSignal<Shelf>,
    files: RwSignal<Option<Files>>,
    /// It can't be seen, or not any more.
    pub closed: RwSignal<bool>,
    pub problem: RwSignal<Option<String>>,
    /// The next page is on its way.
    pub loading: RwSignal<bool>,
    /// Whether the last question was about the next page.
    asked_more: StoredValue<bool>,
    /// Changes with the list, so that a late answer isn't used for another.
    round: StoredValue<u32>,
    asking: StoredValue<bool>,
    subscription: StoredValue<Option<Subscription>, LocalStorage>,
}

impl Lists {
    pub fn new(shell: Shell, visible: Signal<bool>) -> Self {
        let lists = Self {
            shell,
            shelf: RwSignal::new(Shelf::Mine),
            files: RwSignal::new(None),
            closed: RwSignal::new(false),
            problem: RwSignal::new(None),
            loading: RwSignal::new(false),
            asked_more: StoredValue::new(false),
            round: StoredValue::new(0),
            asking: StoredValue::new(false),
            subscription: StoredValue::new_local(None),
        };
        let user = shell.user();
        let user = Memo::new(move |_| user.get());
        let shelf = Memo::new(move |_| lists.shelf.get());
        Effect::new(move |_| {
            if let Some(user) = user.get() {
                shelf.with(|shelf| lists.open(shelf, &user));
            }
        });
        again(
            move || lists.closed.get(),
            may_see,
            move || {
                if let Some(user) = user.get_untracked() {
                    shelf.with_untracked(|shelf| lists.listen(shelf, &user));
                }
            },
        );
        // Lists without news of their own are read again after a break.
        let link = shell.link();
        let online = Memo::new(move |_| link.get() == Link::Online);
        Effect::new(move |before: Option<bool>| {
            let now = online.get() && visible.get();
            if now && before == Some(false) {
                lists.refresh();
            }
            now
        });
        let timer = set_interval_with_handle(
            move || {
                let recent = lists.shelf.with_untracked(|shelf| *shelf == Shelf::Recent);
                let shown = visible.get_untracked() && !document().hidden();
                if recent && shown && online.get_untracked() {
                    lists.refresh();
                }
            },
            RECENT,
        )
        .ok();
        on_cleanup(move || {
            if let Some(timer) = timer {
                timer.clear();
            }
            lists.subscription.try_set_value(None);
        });
        lists
    }

    fn open(self, shelf: &Shelf, user: &Id) {
        self.round.update_value(|round| *round += 1);
        self.asking.set_value(false);
        self.files.set(None);
        self.closed.set(false);
        self.problem.set(None);
        self.loading.set(false);
        let followed = stream(shelf, user);
        self.listen(shelf, user);
        if followed.is_none() {
            self.load();
        }
    }

    /// Hears what is new in it. A list that is closed says so until the first answer.
    fn listen(self, shelf: &Shelf, user: &Id) {
        // What is one's own is also among the recent ones.
        let news = stream(shelf, user).or_else(|| {
            let recent = *shelf == Shelf::Recent;
            recent.then(|| stream(&Shelf::Mine, user)).flatten()
        });
        let round = self.round.get_value();
        let subscription = news.map(|news| {
            self.shell.live().subscribe(&news, move |update| {
                // It can be called once more after its list was left.
                if self.round.try_get_value() == Some(round) {
                    self.hear(update);
                }
            })
        });
        self.subscription.set_value(subscription);
    }

    /// Whether what a stream says is all that there is to know.
    fn follows(&self) -> bool {
        self.shelf
            .with_untracked(|shelf| matches!(shelf, Shelf::Mine | Shelf::Channel(_)))
    }

    fn hear(self, update: &StreamUpdate) {
        match update {
            StreamUpdate::Snapshot { data, .. } if self.follows() => {
                if let Some(page) = read::<Page>(data) {
                    self.replace(page);
                }
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } if kind == "file" => {
                if let Some(News { file }) = read::<News>(data) {
                    self.update(|files| files.changed(file));
                    self.catch_up();
                }
            }
            StreamUpdate::Closed(_) if self.follows() => {
                self.closed.set(true);
                self.files.set(None);
            }
            _ => {}
        }
    }

    fn replace(&self, page: Page) {
        let Some(user) = self.shell.user().get_untracked() else {
            return;
        };
        let shelf = self.shelf.get_untracked();
        self.problem.set(None);
        if self.closed.get_untracked() {
            self.closed.set(false);
        }
        self.files.update(|files| match files {
            Some(files) => files.replace(page),
            None => *files = Some(Files::new(shelf, user, page)),
        });
    }

    fn update(&self, change: impl FnOnce(&mut Files)) {
        self.files.update(|files| {
            if let Some(files) = files {
                change(files);
            }
        });
    }

    /// Reads the list again if no stream says what is new in it. What asks for
    /// it can outlast the view.
    pub fn refresh(&self) {
        if !self.files.is_disposed() && !self.follows() {
            self.load();
        }
    }

    fn load(&self) {
        let lists = *self;
        self.asked_more.set_value(false);
        let round = self.round.get_value();
        let question = List {
            place: self.shelf.get_untracked(),
            after: None,
        };
        spawn_local(async move {
            let page = lists.shell.http().ask(&question).await;
            if lists.round.try_get_value() != Some(round) {
                return;
            }
            match page {
                Ok(page) => lists.replace(page),
                Err(failure) => lists.problem.set(Some(failure.message)),
            }
        });
    }

    /// Asks about what has changed, one after the other.
    fn catch_up(self) {
        if self.asking.get_value() {
            return;
        }
        self.asking.set_value(true);
        let round = self.round.get_value();
        spawn_local(async move {
            loop {
                let here = || self.round.try_get_value() == Some(round);
                if !here() {
                    return;
                }
                let next = self
                    .files
                    .try_update_untracked(|files| files.as_mut()?.ask())
                    .flatten();
                let failed = match next {
                    None => break,
                    Some(Ask::One(open)) => {
                        let found = self.shell.http().ask::<Open>(&open).await;
                        if !here() {
                            return;
                        }
                        let id = open.file;
                        match found {
                            Ok(found) => {
                                self.update(|files| files.seen(&id, Some(found.file)));
                                None
                            }
                            Err(failure) if failure.code == Code::NotFound => {
                                self.update(|files| files.seen(&id, None));
                                None
                            }
                            Err(_) => Some(Some(id)),
                        }
                    }
                    Some(Ask::All(list)) => {
                        let page = self.shell.http().ask(&list).await;
                        if !here() {
                            return;
                        }
                        match page {
                            Ok(page) => {
                                self.replace(page);
                                None
                            }
                            Err(_) => Some(None),
                        }
                    }
                };
                if let Some(failed) = failed {
                    self.update(|files| files.failed(failed));
                    pause(AGAIN).await;
                }
            }
            self.asking.try_set_value(false);
        });
    }

    /// The page after those that are here.
    pub fn more(&self) {
        let lists = *self;
        let next = self
            .files
            .with_untracked(|files| files.as_ref().and_then(Files::more));
        let Some(next) = next.filter(|_| !self.loading.get_untracked()) else {
            return;
        };
        self.loading.set(true);
        self.asked_more.set_value(true);
        let round = self.round.get_value();
        spawn_local(async move {
            let page = lists.shell.http().ask(&next).await;
            if lists.round.try_get_value() != Some(round) {
                return;
            }
            lists.loading.set(false);
            match page {
                Ok(page) => {
                    lists.problem.set(None);
                    lists.update(|files| files.join(page));
                }
                Err(failure) => lists.problem.set(Some(failure.message)),
            }
        });
    }

    /// Asks again for what [`Lists::problem`] is about.
    pub fn retry(&self) {
        if self.asked_more.get_value() {
            self.more();
        } else {
            self.load();
        }
    }

    /// Reads the list. Tracks it. `None` until it is here.
    pub fn read<T>(&self, read: impl FnOnce(&Files) -> T) -> Option<T> {
        self.files.with(|files| files.as_ref().map(read))
    }

    pub fn file(&self, id: &Id) -> Option<File> {
        let find = |files: &Files| files.files().iter().find(|file| file.id == *id).cloned();
        self.read(find).flatten()
    }
}
