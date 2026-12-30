//! Choosing people, and starting a conversation with them.
use crate::workspace;
use aulora_api::{
    Id,
    access::{MAX_GROUP, OpenDirect},
    people::{After, Directory, Section},
};
use aulora_client_chat::mentions::suggest;
use aulora_web_identity::act;
use aulora_web_shell::{Route, failed};
use aulora_web_ui::{Dialog, For, Show, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};
use std::collections::BTreeSet;

/// People by name, a page at a time, as the server finds them.
#[derive(Clone, Copy)]
pub struct Finder {
    /// Whoever the server found last. [`Finder::found`] says who of them may be shown.
    people: RwSignal<Vec<Id>>,
    /// The words that these were found for.
    sought: RwSignal<String>,
    /// The words that the server answered last, also with a refusal.
    settled: RwSignal<String>,
    pub next: RwSignal<Option<After>>,
    pub problem: RwSignal<Option<String>>,
    pub search: RwSignal<String>,
    round: StoredValue<u32>,
}

impl Default for Finder {
    fn default() -> Self {
        Self::new()
    }
}

impl Finder {
    pub fn new() -> Self {
        Self::of(RwSignal::new(String::new()))
    }

    /// Finds whatever is in this field.
    pub fn of(search: RwSignal<String>) -> Self {
        let finder = Self {
            people: RwSignal::new(vec![]),
            sought: RwSignal::new(String::new()),
            settled: RwSignal::new(String::new()),
            next: RwSignal::new(None),
            problem: RwSignal::new(None),
            search,
            round: StoredValue::new(0),
        };
        Effect::new(move |_| {
            finder.search.track();
            finder.load(None);
        });
        finder
    }

    /// Those who were found. While somebody types and the server hasn't answered to all of it
    /// yet, only those among the last ones whose name has the words: nobody may choose
    /// somebody whom they didn't look for. Tracks it.
    pub fn found(&self) -> Vec<Id> {
        let people = self.people.get();
        let words = self.search.with(|search| search.trim().to_owned());
        if self.sought.with(|sought| *sought == words) {
            return people;
        }
        let names: Vec<String> = people.iter().map(|id| workspace().name(id)).collect();
        let fitting = suggest(&words, names.iter().map(String::as_str), names.len());
        fitting.into_iter().map(|at| people[at].clone()).collect()
    }

    /// Whether the server has said something to what stands in the field, or couldn't be
    /// asked. Tracks it.
    pub fn is_settled(&self) -> bool {
        self.search
            .with(|search| self.settled.with(|settled| settled == search.trim()))
    }

    pub fn more(&self) {
        // The place in the list of other words says nothing about these.
        let search = self.search.get_untracked();
        let goes_on = self.sought.with_untracked(|sought| sought == search.trim());
        let next = self.next.get_untracked().filter(|_| goes_on);
        self.load(next);
    }

    fn load(&self, after: Option<After>) {
        let finder = *self;
        self.round.update_value(|round| *round += 1);
        let own = self.round.get_value();
        let first = after.is_none();
        let search = self.search.get_untracked().trim().to_owned();
        let words = search.clone();
        let question = Directory {
            section: Section::All,
            search: (!search.is_empty()).then_some(search),
            after,
        };
        spawn_local(async move {
            let found = workspace().shell().http().ask(&question).await;
            // Something else was typed, or the view is gone.
            if finder.round.try_get_value() != Some(own) {
                return;
            }
            match found {
                Ok(page) => {
                    let found: Vec<Id> = page.items.iter().map(|p| p.user.clone()).collect();
                    workspace().meet(page.items);
                    finder.people.update(|people| {
                        if first {
                            people.clear();
                        }
                        people.extend(found);
                    });
                    finder.sought.set(words.clone());
                    finder.next.set(page.next);
                    finder.problem.set(None);
                }
                Err(failure) => finder.problem.set(Some(failure.message)),
            }
            finder.settled.set(words);
        });
    }
}

/// A field to find one person by name. `choose` gets whoever is clicked.
pub(crate) fn find(label: &'static str, hint: &'static str, choose: Callback<Id>) -> AnyView {
    let finder = Finder::new();
    let found = move || {
        // Nobody wants a list of everybody before the first letter.
        let typed = finder.search.with(|text| !text.trim().is_empty());
        let mut people = finder.found();
        people.truncate(if typed { 5 } else { 0 });
        let shared = workspace().shared_names(&people);
        let people = people.into_iter().map(|id| {
            let name = workspace().told_apart(&id, &shared);
            view! {
                <li>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            choose.run(id.clone());
                            finder.search.set(String::new());
                        }
                    >
                        {name}
                    </button>
                </li>
            }
        });
        people.collect_view()
    };
    view! {
        <TextField label value=finder.search required=false hint />
        {failed(workspace().shell(), move || finder.problem.get(), move || finder.more())}
        <ul role="list" class="actions" aria-label=format!("{label}: people with this name")>
            {found}
        </ul>
    }
    .into_any()
}

/// Whom somebody has chosen, and what a click on one person does.
#[derive(Clone, Copy)]
pub struct Chosen {
    pub people: Signal<BTreeSet<Id>>,
    /// Whether that person is one of them from now on.
    pub change: Callback<(Id, bool)>,
}

impl From<RwSignal<BTreeSet<Id>>> for Chosen {
    /// A choice that nobody else knows of yet.
    fn from(people: RwSignal<BTreeSet<Id>>) -> Self {
        let change = Callback::new(move |(id, on): (Id, bool)| {
            people.update(|people| {
                if on {
                    people.insert(id);
                } else {
                    people.remove(&id);
                }
            });
        });
        Self {
            people: people.into(),
            change,
        }
    }
}

/// The members of the workspace as checkboxes, without oneself.
#[component]
pub fn PeoplePicker(#[prop(into)] chosen: Chosen) -> impl IntoView {
    let finder = Finder::new();
    let own = workspace().shell().user();
    let shown = move || {
        let own = own.get();
        let mut shown = finder.found();
        shown.retain(|id| Some(id) != own.as_ref());
        shown
    };
    let shared = Memo::new(move |_| workspace().shared_names(&shown()));
    view! {
        <TextField label="Find by name" value=finder.search required=false />
        {failed(workspace().shell(), move || finder.problem.get(), move || finder.more())}
        <ul role="list" class="choices-list" aria-label="People">
            <For
                each=shown
                key=Clone::clone
                children=move |id: Id| {
                    let (own, named) = (id.clone(), id.clone());
                    let checked = Signal::derive(move || chosen.people.with(|c| c.contains(&own)));
                    let change = Callback::new(move |on: bool| chosen.change.run((id.clone(), on)));
                    view! {
                        <li>
                            <Toggle
                                label=Signal::derive(move || {
                                    shared.with(|shared| workspace().told_apart(&named, shared))
                                })
                                checked
                                on_change=change
                            />
                        </li>
                    }
                }
            />
        </ul>
        <Show when=move || finder.next.with(Option::is_some)>
            <button class="button" type="button" on:click=move |_| finder.more()>
                "Show more people"
            </button>
        </Show>
    }
}

/// Opens the conversation with these people. The same ones always get the
/// same conversation.
pub async fn talk_to(users: Vec<Id>) -> bool {
    let shell = workspace().shell();
    let from = shell.route().get_untracked();
    let group = users.len() > 1;
    let Some(channel) = act(shell, &OpenDirect { users, group }).await else {
        return false;
    };
    shell.follow(from.as_ref(), &Route::Channel(channel));
    true
}

#[component]
pub fn NewConversation(open: RwSignal<bool>) -> impl IntoView {
    let chosen = RwSignal::new(BTreeSet::<Id>::new());
    Effect::new(move |_| {
        if open.get() {
            chosen.set(BTreeSet::new());
        }
    });
    let count = move || chosen.with(BTreeSet::len);
    let start = move |_| {
        let users = chosen.get_untracked().into_iter().collect();
        spawn_local(async move {
            if talk_to(users).await {
                open.try_set(false);
            }
        });
    };
    view! {
        <Dialog open title="New conversation">
            <PeoplePicker chosen />
            <Show when=move || { count() + 1 > MAX_GROUP }>
                <p class="problem">{format!("A group has at most {MAX_GROUP} people.")}</p>
            </Show>
            <button
                class="button primary"
                type="button"
                disabled=move || { count() == 0 || count() + 1 > MAX_GROUP }
                on:click=start
            >
                "Start"
            </button>
        </Dialog>
    }
}
