//! The notes of one account, for all tabs and windows that show some of them.

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use aulora_account::{Accounts, Now as Clock, Told};
use aulora_api::Id;
use aulora_feature::Access;
use aulora_notebook::{Keeper, Notebook, Now, Out, Runner, Say, Step};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, Task};

type Offer = dyn Fn(Vec<String>, &mut App);

/// Offers words for copying that have no other place.
#[derive(Clone)]
pub(crate) struct Rescue(pub Rc<Offer>);
impl Global for Rescue {}

/// The notes of every account that anybody has asked about. They stay while the account does,
/// so that what isn't saved goes on without a tab.
#[derive(Default)]
struct Books(BTreeMap<u64, Entity<Model>>);
impl Global for Books {}

pub(crate) struct Model {
    access: Access,
    /// Nothing once the account is gone.
    runner: Option<Runner>,
    /// It works in the store's thread.
    keeper: Arc<Mutex<Keeper>>,
    /// People whose names were asked for.
    met: BTreeSet<Id>,
    wake: Option<Task<()>>,
    _follows: [Subscription; 4],
}

impl EventEmitter<Say> for Model {}

impl Model {
    /// The one for this account, if there is one yet.
    pub fn known(access: &Access, cx: &App) -> Option<Entity<Self>> {
        let books = cx.try_global::<Books>()?;
        books.0.get(&access.number()).cloned()
    }

    /// Nothing once nobody is signed in there.
    pub fn of(access: &Access, cx: &mut App) -> Option<Entity<Self>> {
        if let Some(known) = Self::known(access, cx) {
            return Some(known);
        }
        let me = access.workspace(cx)?.kept.user.clone();
        let own = access.clone();
        let model = cx.new(|cx| Self::new(own, me, cx));
        let books = &mut cx.default_global::<Books>().0;
        books.insert(access.number(), model.clone());
        Some(model)
    }

    fn new(access: Access, me: Id, cx: &mut Context<Self>) -> Self {
        let hears = access.hear(cx, |this, told, cx| {
            if matches!(told, Told::Left { .. } | Told::SignedIn { .. }) {
                return this.look_around(cx);
            }
            if let Told::Lapsed { .. } = told {
                // It is all there again after the next sign-in.
                this.with(cx, Notebook::pause);
                return this.leave(false, cx);
            }
            this.drive(cx, |runner, accounts, now| {
                ((), runner.told(accounts, told, now))
            });
        });
        // Names come without a step of the notes.
        let watches = access.watch(cx, |_, cx| cx.notify());
        // Typing waits for a pause before it is written down.
        let rests = access.on_rest(cx, |this, cx| this.with(cx, Notebook::pause));
        // The system can end the app without that.
        let quits = cx.on_app_quit(|this: &mut Self, cx| {
            this.with(cx, Notebook::pause);
            // After all that was asked of the store before.
            let done = this.access.store(|_| (), cx);
            async move {
                done.await;
            }
        });
        let number = access.number();
        let begun = access.run(cx, |accounts, now| {
            let (runner, mut step) = Runner::new(accounts, number, me, now);
            let dos = std::mem::take(&mut step.dos);
            ((runner, step), dos)
        });
        let (runner, step) = begun.unzip();
        let mut this = Self {
            access,
            runner,
            keeper: Arc::default(),
            met: BTreeSet::new(),
            wake: None,
            _follows: [hears, watches, rests, quits],
        };
        if let Some(step) = step {
            this.follow(step, cx);
        }
        this
    }

    /// Another sign-in can have taken the place of this account, or somebody signed out.
    fn look_around(&mut self, cx: &mut Context<Self>) {
        if self.access.workspace(cx).is_none() {
            self.leave(true, cx);
        }
    }

    /// Nothing stays here. `rescues` is for words that are nowhere else then.
    fn leave(&mut self, rescues: bool, cx: &mut Context<Self>) {
        let Some(mut runner) = self.runner.take() else {
            return;
        };
        self.wake = None;
        let words = runner.leave().into_iter().map(|own| own.text);
        if rescues {
            Self::rescue(words.collect(), cx);
        }
        let number = self.access.number();
        // This is one of them.
        cx.defer(move |cx| {
            cx.default_global::<Books>().0.remove(&number);
        });
        cx.emit(Say::Library);
        cx.notify();
    }

    fn rescue(words: Vec<String>, cx: &mut Context<Self>) {
        if !words.is_empty()
            && let Some(rescue) = cx.try_global::<Rescue>().cloned()
        {
            // Whoever shows them can want to read this.
            cx.defer(move |cx| rescue.0(words, cx));
        }
    }

    /// Jump asks for the titles while it is drawn. They come behind it: until then it has what
    /// this computer knows.
    pub fn need_titles(this: &Entity<Self>, cx: &App) {
        let open = |book: &Notebook| book.is_library_open();
        if this.read(cx).book().is_none_or(open) {
            return;
        }
        let this = this.downgrade();
        cx.spawn(async move |cx| {
            let _ = this.update(cx, |this, cx| this.with(cx, Notebook::open_library));
        })
        .detach();
    }

    /// Nothing once the account is gone.
    pub fn book(&self) -> Option<&Notebook> {
        self.runner.as_ref().map(Runner::book)
    }

    pub fn now(&self, cx: &App) -> Now {
        Now {
            ticks: self.access.now(cx).ticks,
            server: self.access.server_time(cx),
        }
    }

    fn drive<T>(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Runner, &mut Accounts, Clock) -> (T, Step),
    ) -> Option<T> {
        let runner = self.runner.as_mut()?;
        let (value, step) = self.access.run(cx, |accounts, now| {
            let (value, mut step) = call(runner, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            ((value, step), dos)
        })?;
        self.follow(step, cx);
        Some(value)
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        let Step {
            jobs, says, wake, ..
        } = step;
        if !jobs.is_empty() {
            let keeper = self.keeper.clone();
            let without: Vec<_> = jobs.iter().filter_map(|job| job.without_store()).collect();
            let work = move |store: &mut _| {
                // If one job broke off, the others are still good.
                let mut keeper = keeper.lock().unwrap_or_else(PoisonError::into_inner);
                let jobs = jobs.into_iter();
                jobs.flat_map(|job| keeper.run(store, job))
                    .collect::<Vec<_>>()
            };
            let done = self.access.store(work, cx);
            cx.spawn(async move |this, cx| {
                let backs = done.await.unwrap_or(without);
                if !backs.is_empty() {
                    let _ = this.update(cx, |this, cx| {
                        this.drive(cx, |runner, accounts, now| {
                            ((), runner.back(accounts, backs, now))
                        });
                    });
                }
            })
            .detach();
        }
        self.wake = wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let after = Duration::from_millis(after);
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| {
                    this.drive(cx, |runner, accounts, now| ((), runner.tick(accounts, now)));
                });
            })
        });
        if !says.is_empty() {
            cx.notify();
        }
        for say in says {
            match say {
                Say::Rescue(words) => {
                    Self::rescue(words.into_iter().map(|own| own.text).collect(), cx);
                }
                say => cx.emit(say),
            }
        }
    }

    /// Lets a view use the notes.
    pub fn with(&mut self, cx: &mut Context<Self>, call: impl FnOnce(&mut Notebook, Now) -> Out) {
        self.act(cx, |book, now| ((), call(book, now)));
    }

    /// The same for what has an outcome. [`Say::Acted`] brings that, under this number.
    pub fn act<T>(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Notebook, Now) -> (T, Out),
    ) -> Option<T> {
        self.drive(cx, |runner, accounts, now| runner.with(accounts, now, call))
    }

    /// Finds out what these people are called, once.
    pub fn meet(&mut self, people: impl IntoIterator<Item = Id>, cx: &mut Context<Self>) {
        let people = people.into_iter();
        let new: Vec<Id> = people.filter(|it| self.met.insert(it.clone())).collect();
        self.access.meet(new, cx);
    }

    pub fn called(&self, person: &Id, cx: &App) -> String {
        let account = self.access.workspace(cx);
        let name = account.map_or("…", |account| account.lists.called(person));
        name.to_owned()
    }
}
