//! New cards at the end of a column. What was typed stays on screen until the
//! server has it, over an interruption too.
use crate::model::Open;
use aulora_api::{Id, board::CreateCard};
use aulora_web_shell::pause;
use aulora_web_ui::{For, Show, TextField, focus_when_drawn};
use leptos::{html::Input, prelude::*, task::spawn_local};
use std::time::Duration;

/// A new card appears with the news of the board, a moment after the answer.
const NEWS: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq)]
enum Way {
    Going,
    /// The server has it as this card.
    Made(Id),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
struct New {
    number: u32,
    title: String,
    way: Way,
}

#[derive(Clone, Copy)]
struct Adding {
    open: Open,
    /// The board and the column.
    place: StoredValue<(Id, String)>,
    /// In the order in which they were typed.
    cards: RwSignal<Vec<New>>,
    last: StoredValue<u32>,
    busy: StoredValue<bool>,
    title: RwSignal<String>,
    writing: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
}

impl Adding {
    fn add(self) {
        let title = self.title.get_untracked().trim().to_owned();
        if title.is_empty() {
            return;
        }
        self.last.update_value(|last| *last += 1);
        self.cards.update(|cards| {
            cards.push(New {
                number: self.last.get_value(),
                title,
                way: Way::Going,
            });
        });
        self.title.set(String::new());
        self.problem.set(None);
        self.send();
    }

    /// One after the other, so that they stand in the order of typing. Without
    /// a connection each waits for the next one.
    fn send(self) {
        if self.busy.get_value() {
            return;
        }
        self.busy.set_value(true);
        let shell = self.open.shell;
        let user = shell.user().get_untracked();
        spawn_local(async move {
            while let Some(card) = self.next() {
                let Some((board, column)) = self.place.try_get_value() else {
                    return;
                };
                let command = CreateCard {
                    board,
                    column,
                    title: card.title.clone(),
                    github_link: None,
                };
                let answer = shell.live().run(&command).await;
                if shell.user().get_untracked() != user {
                    // Whoever is here now didn't write it.
                    return;
                }
                match answer {
                    Ok(id) => self.made(card.number, id),
                    Err(failure) => self.failed(card, failure.message),
                }
            }
            self.busy.try_set_value(false);
        });
    }

    fn next(self) -> Option<New> {
        let going = |cards: &Vec<New>| cards.iter().find(|card| card.way == Way::Going).cloned();
        self.cards.try_with_untracked(going).flatten()
    }

    fn stands(self, number: u32, way: Way) {
        self.cards.try_update(|cards| {
            if let Some(own) = cards.iter_mut().find(|own| own.number == number) {
                own.way = way;
            }
        });
    }

    fn made(self, number: u32, id: Id) {
        self.stands(number, Way::Made(id));
        spawn_local(async move {
            pause(NEWS).await;
            self.drop(number);
        });
    }

    fn failed(self, card: New, why: String) {
        let Some(typed) = self.title.try_get_untracked() else {
            // The column is gone, and this with it.
            let title = card.title;
            self.open
                .shell
                .tell(format!("“{title}” wasn't added. {why}"));
            return;
        };
        if typed.is_empty() {
            // Back to where it can be changed.
            self.drop(card.number);
            self.title.set(card.title);
            self.problem.set(Some(why));
            self.writing.set(true);
        } else {
            self.stands(card.number, Way::Failed(why));
        }
    }

    fn drop(self, number: u32) {
        self.cards
            .try_update(|cards| cards.retain(|own| own.number != number));
    }

    /// Those that aren't among the cards of the board yet.
    fn shown(self) -> Vec<New> {
        let mut cards = self.cards.get();
        cards.retain(|card| match &card.way {
            Way::Made(id) => self.open.card(id).is_none(),
            _ => true,
        });
        cards
    }
}

#[component]
pub fn NewCard(open: Open, board: Id, column: String) -> impl IntoView {
    let adding = Adding {
        open,
        place: StoredValue::new((board, column)),
        cards: RwSignal::new(vec![]),
        last: StoredValue::new(0),
        busy: StoredValue::new(false),
        title: RwSignal::new(String::new()),
        writing: RwSignal::new(false),
        problem: RwSignal::new(None),
    };
    let Adding { title, writing, .. } = adding;
    open.shell.protect(Signal::derive(move || {
        let waits = |card: &New| !matches!(card.way, Way::Made(_));
        adding.cards.with(|cards| cards.iter().any(waits))
    }));
    let node = NodeRef::<Input>::new();
    let focused = focus_when_drawn(node);
    let begin = move |_| {
        focused.set_value(true);
        writing.set(true);
    };
    let row = move |card: New| {
        let number = card.number;
        let why = Memo::new(move |_| {
            adding.cards.with(|cards| {
                let own = cards.iter().find(|own| own.number == number)?;
                match &own.way {
                    Way::Failed(why) => Some(why.clone()),
                    _ => None,
                }
            })
        });
        let again = move |_| {
            adding.stands(number, Way::Going);
            adding.send();
        };
        view! {
            <li class="tile coming">
                <span>{card.title}</span>
                <Show
                    when=move || why.with(Option::is_some)
                    fallback=|| view! { <span class="hint">"Adding…"</span> }
                >
                    <span class="problem" role="alert">
                        {move || why.get()}
                    </span>
                    <div class="actions">
                        <button class="link" type="button" on:click=again>
                            "Try again"
                        </button>
                        <button class="link" type="button" on:click=move |_| adding.drop(number)>
                            "Discard"
                        </button>
                    </div>
                </Show>
            </li>
        }
    };
    let coming = Memo::new(move |_| adding.shown());
    view! {
        <div class="new-card">
            <Show when=move || coming.with(|cards| !cards.is_empty())>
                <ul role="list" aria-label="Cards on their way">
                    <For each=move || coming.get() key=|card| card.number children=row />
                </ul>
            </Show>
            <Show when=move || open.may(|rights| rights.arrange().is_ok())>
                <Show
                    when=move || writing.get()
                    fallback=move || {
                        view! {
                            <button class="button" type="button" on:click=begin>
                                "Add a card"
                            </button>
                        }
                    }
                >
                    <form on:submit=move |event| {
                        event.prevent_default();
                        adding.add();
                    }>
                        <TextField label="Title of the new card" value=title node />
                        <p class="problem" role="alert">
                            {move || adding.problem.get()}
                        </p>
                        <div class="actions">
                            <button class="button primary" type="submit">
                                "Add"
                            </button>
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| writing.set(false)
                            >
                                "Close"
                            </button>
                        </div>
                    </form>
                </Show>
            </Show>
        </div>
    }
}
