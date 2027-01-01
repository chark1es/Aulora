//! New cards at the end of a column. What was typed stays on screen until the
//! server has it, over an interruption too. All of it is one draft of the board,
//! so it is also there after the page was closed, and without its column:
//! see `strays.rs`.
use crate::{card::board_stream, model::Open};
use aulora_api::{
    Id,
    board::{Column, CreateCard},
    decode, read,
};
use aulora_web_client::Link;
use aulora_web_identity::{End, Once};
use aulora_web_shell::{Draft, UNSETTLED, UNSTORED, pause};
use aulora_web_ui::{For, Show, TextField, focus_when_drawn};
use leptos::{html::Input, prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A new card appears with the news of the board, a moment after the answer.
const NEWS: Duration = Duration::from_secs(5);

const UNSURE: &str =
    "Nobody can say any more whether this was added. Look for it on the board first.";
const EARLIER: &str = "You wrote this earlier, and it wasn't added.";
const COLUMN_GONE: &str = "Its column isn't there any more.";

#[derive(Clone, PartialEq)]
enum Way {
    Going,
    /// The server has it as this card.
    Made(Id),
    Failed(String),
}

#[derive(Clone, PartialEq)]
struct New {
    /// The same one after a reload, so that no card is made twice.
    once: Once,
    column: String,
    title: String,
    way: Way,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    once: Once,
    column: String,
    title: String,
    /// Why it wasn't added. Nothing while that isn't known.
    why: Option<String>,
}

/// The draft.
#[derive(Default, Serialize, Deserialize)]
struct Stored {
    cards: Vec<Kept>,
    /// What stands in the field of a column, by the column.
    typed: Vec<(String, String)>,
    /// For whoever loses the board: see `Draft::named`.
    words: String,
}

/// Names something that didn't get in.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Card(Id),
    /// What was being typed for this column.
    Typed(String),
}

/// A title without a column.
#[derive(Clone, PartialEq)]
pub struct Stray {
    pub key: Key,
    pub title: String,
    /// Why it isn't on the board. Nothing while the server is asked.
    pub why: Option<String>,
}

/// The new cards of one board. It lives as long as the view of that board.
#[derive(Clone, Copy)]
pub struct Adding {
    pub open: Open,
    board: StoredValue<Id>,
    /// In the order in which they were typed.
    cards: RwSignal<Vec<New>>,
    typed: RwSignal<Vec<(String, String)>>,
    /// Why the last title of a column is in its field again.
    problem: RwSignal<Option<(String, String)>>,
    busy: StoredValue<bool>,
    draft: Draft,
}

fn stored(cards: &[New], typed: &[(String, String)]) -> String {
    let kept = |card: &New| {
        let why = match &card.way {
            Way::Made(_) => return None,
            Way::Going => None,
            Way::Failed(why) => Some(why.clone()),
        };
        Some(Kept {
            once: card.once.clone(),
            column: card.column.clone(),
            title: card.title.clone(),
            why,
        })
    };
    let cards: Vec<Kept> = cards.iter().filter_map(kept).collect();
    let typed = typed.iter().filter(|(_, title)| !title.trim().is_empty());
    let typed: Vec<(String, String)> = typed.cloned().collect();
    if cards.is_empty() && typed.is_empty() {
        return String::new();
    }
    let titles = cards.iter().map(|card| card.title.as_str());
    let titles = titles.chain(typed.iter().map(|(_, title)| title.as_str()));
    let words = titles.collect::<Vec<_>>().join("\n");
    let all = Stored {
        cards,
        typed,
        words,
    };
    serde_json::to_string(&all).unwrap_or_default()
}

impl Adding {
    pub fn new(open: Open, board: Id) -> Self {
        let shell = open.shell;
        let name = Signal::derive(move || {
            let board = open.read(|live| live.board().name.clone())?;
            Some(format!("New cards for the board “{board}”"))
        });
        let draft = Draft::new(shell, board_stream(&board), "new-cards".into());
        let draft = draft.named(name, Some("words"));
        let adding = Self {
            open,
            board: StoredValue::new(board),
            cards: RwSignal::new(vec![]),
            typed: RwSignal::new(vec![]),
            problem: RwSignal::new(None),
            busy: StoredValue::new(false),
            draft,
        };
        let Self { cards, typed, .. } = adding;
        draft.keeps(
            move || cards.with(|cards| typed.with(|typed| stored(cards, typed))),
            move |left| adding.found(left),
        );
        // What an earlier page left goes on by itself.
        let link = shell.link();
        Effect::new(move |_| {
            if link.get() == Link::Online {
                adding.send();
            }
        });
        // The shell gives the words back with the board's other drafts.
        Effect::new(move |_| {
            if !open.gone.get() {
                return;
            }
            let titles = cards.with_untracked(|cards| {
                let waits = cards
                    .iter()
                    .filter(|card| !matches!(card.way, Way::Made(_)));
                waits.map(|card| card.title.clone()).collect::<Vec<_>>()
            });
            if !titles.is_empty() && !draft.is_kept() {
                shell.tell(format!("These cards weren't added: {}.", titles.join(", ")));
            }
            cards.set(vec![]);
            typed.set(vec![]);
            adding.problem.set(None);
        });
        shell.protect(Signal::derive(move || {
            let waits = |card: &New| !matches!(card.way, Way::Made(_));
            cards.with(|cards| cards.iter().any(waits))
        }));
        adding
    }

    /// An earlier page left this, or this one before a long time without the server.
    fn found(self, left: &str) {
        let shell = self.open.shell;
        let Some(left) = decode::<Stored>(left.as_bytes()) else {
            return;
        };
        let again = |own: Kept| New {
            way: match own.why {
                Some(why) => Way::Failed(why),
                None if own.once.is_old(shell) => Way::Failed(UNSURE.into()),
                None => Way::Going,
            },
            once: own.once,
            column: own.column,
            title: own.title,
        };
        let mut all: Vec<New> = left.cards.into_iter().map(again).collect();
        for (column, title) in left.typed {
            if self.typed(&column).is_empty() {
                self.write(&column, title);
                continue;
            }
            // Something newer is in the field.
            let command = self.command(&column, &title);
            all.push(New {
                once: Once::new(shell, &command),
                column,
                title,
                way: Way::Failed(EARLIER.into()),
            });
        }
        if !all.is_empty() {
            // They were first.
            self.cards.update(|cards| {
                all.append(cards);
                *cards = all;
            });
            self.send();
        }
    }

    fn command(self, column: &str, title: &str) -> CreateCard {
        CreateCard {
            board: self.board.get_value(),
            column: column.to_owned(),
            title: title.to_owned(),
            github_link: None,
        }
    }

    /// Puts a new card at the end of a column.
    fn put(self, column: String, title: String) {
        let once = Once::new(self.open.shell, &self.command(&column, &title));
        self.cards.update(|cards| {
            cards.push(New {
                once,
                column,
                title,
                way: Way::Going,
            });
        });
        self.send();
    }

    /// One after the other, so that they stand in the order of typing. Without
    /// a connection each waits for the next one. None leaves before this browser has it with its
    /// operation: after a crash its title would be in the field again, as if nobody had sent it, and
    /// somebody would make the card a second time.
    fn send(self) {
        if self.busy.get_value() || self.next().is_none() {
            return;
        }
        self.busy.set_value(true);
        let shell = self.open.shell;
        let user = shell.user().get_untracked();
        spawn_local(async move {
            while let Some(card) = self.next() {
                self.draft.keeps_now();
                let Some(stored) = self.draft.stores() else {
                    self.failed(card, UNSTORED.into());
                    continue;
                };
                if !stored.is_quick().await {
                    if shell.user().get_untracked() == user {
                        shell.tell(format!("“{}” isn't added yet. {UNSETTLED}", card.title));
                    }
                    stored.ends().await;
                }
                if shell.user().get_untracked() != user {
                    return;
                }
                let end = card.once.run(shell).await;
                if shell.user().get_untracked() != user {
                    // Whoever is here now didn't write it.
                    return;
                }
                match end {
                    End::Done(output) => match read::<Id>(&output) {
                        Some(id) => self.made(card.once.op, id),
                        None => self.drop(&card.once.op),
                    },
                    End::Refused(why) => self.failed(card, why),
                    // The same one goes again.
                    End::Unclear => pause(NEWS).await,
                }
            }
            self.busy.try_set_value(false);
        });
    }

    fn next(self) -> Option<New> {
        let going = |cards: &Vec<New>| cards.iter().find(|card| card.way == Way::Going).cloned();
        self.cards.try_with_untracked(going).flatten()
    }

    fn stands(self, op: &Id, way: Way) {
        self.cards.try_update(|cards| {
            if let Some(own) = cards.iter_mut().find(|own| own.once.op == *op) {
                own.way = way;
            }
        });
    }

    fn made(self, op: Id, id: Id) {
        self.stands(&op, Way::Made(id));
        spawn_local(async move {
            pause(NEWS).await;
            self.drop(&op);
        });
    }

    fn failed(self, card: New, why: String) {
        if self.cards.is_disposed() {
            // The board is closed. The next time that it is open, this stands there.
            let title = card.title;
            let shell = self.open.shell;
            shell.tell(format!("“{title}” wasn't added. {why}"));
            return;
        }
        let is_there = untrack(|| self.has(&card.column));
        if is_there && untrack(|| self.typed(&card.column)).is_empty() {
            // Back to where it can be changed.
            self.drop(&card.once.op);
            self.write(&card.column, card.title);
            self.problem.set(Some((card.column, why)));
        } else {
            self.stands(&card.once.op, Way::Failed(why));
        }
    }

    fn drop(self, op: &Id) {
        self.cards
            .try_update(|cards| cards.retain(|own| own.once.op != *op));
    }

    /// A refused one again, as a new one: the server gives the old one the same answer.
    fn retry(self, op: &Id) {
        let card = self.cards.with_untracked(|cards| {
            let own = cards.iter().find(|own| own.once.op == *op);
            own.cloned()
        });
        if let Some(card) = card {
            self.drop(op);
            self.put(card.column, card.title);
        }
    }

    /// What stands in the field of a column. Tracks it.
    fn typed(self, column: &str) -> String {
        self.typed.with(|typed| {
            let own = typed.iter().find(|(own, _)| own == column);
            own.map(|(_, title)| title.clone()).unwrap_or_default()
        })
    }

    fn write(self, column: &str, title: String) {
        if untrack(|| self.typed(column)) == title {
            return;
        }
        self.typed.update(|typed| {
            typed.retain(|(own, _)| own != column);
            if !title.is_empty() {
                typed.push((column.to_owned(), title));
            }
        });
    }

    pub fn columns(self) -> Option<Vec<Column>> {
        self.open.read(|live| live.board().columns.clone())
    }

    /// Whether the board has this column. Nobody knows before it is here.
    fn has(self, column: &str) -> bool {
        let columns = self.columns();
        columns.is_none_or(|all| all.iter().any(|own| own.id == column))
    }

    /// Those of a column that aren't among the cards of the board yet.
    fn shown(self, column: &str) -> Vec<New> {
        let mut cards = self.cards.get();
        cards.retain(|card| {
            let is_here = |id: &Id| self.open.card(id).is_some();
            card.column == column && !matches!(&card.way, Way::Made(id) if is_here(id))
        });
        cards
    }

    /// What has no column any more. Tracks it.
    pub fn strays(self) -> Vec<Stray> {
        let cards = self.cards.get().into_iter();
        let cards = cards.filter_map(|card| {
            let why = match card.way {
                Way::Made(_) => return None,
                Way::Going => None,
                Way::Failed(why) => Some(why),
            };
            let stray = Stray {
                key: Key::Card(card.once.op),
                title: card.title,
                why,
            };
            (!self.has(&card.column)).then_some(stray)
        });
        let typed = self.typed.get().into_iter();
        let typed = typed.filter_map(|(column, title)| {
            let is_stray = !title.trim().is_empty() && !self.has(&column);
            is_stray.then(|| Stray {
                key: Key::Typed(column),
                title,
                why: Some(COLUMN_GONE.into()),
            })
        });
        cards.chain(typed).collect()
    }

    pub fn throw_away(self, stray: &Stray) {
        match &stray.key {
            Key::Card(op) => self.drop(op),
            Key::Typed(column) => self.write(column, String::new()),
        }
    }

    /// Makes the card in this column after all.
    pub fn move_to(self, stray: &Stray, column: String) {
        self.throw_away(stray);
        self.put(column, stray.title.trim().to_owned());
    }
}

#[component]
pub fn NewCard(adding: Adding, column: String) -> impl IntoView {
    let open = adding.open;
    let left = untrack(|| adding.typed(&column));
    let writing = RwSignal::new(!left.is_empty());
    let title = RwSignal::new(left);
    let column = StoredValue::new(column);
    // The field and the draft, whichever of them has changed.
    Effect::new(move |_| {
        let now = title.get();
        column.with_value(|column| adding.write(column, now));
    });
    Effect::new(move |_| {
        let now = column.with_value(|column| adding.typed(column));
        if title.with_untracked(|title| *title != now) {
            if !now.is_empty() {
                writing.set(true);
            }
            title.set(now);
        }
    });
    let problem = Memo::new(move |_| {
        adding.problem.with(|problem| {
            let (own, why) = problem.as_ref()?;
            column
                .with_value(|column| own == column)
                .then(|| why.clone())
        })
    });
    Effect::new(move |_| {
        if problem.with(Option::is_some) {
            writing.set(true);
        }
    });
    let node = NodeRef::<Input>::new();
    let focused = focus_when_drawn(node);
    let begin = move |_| {
        focused.set_value(true);
        writing.set(true);
    };
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let wanted = title.get_untracked().trim().to_owned();
        if wanted.is_empty() {
            return;
        }
        title.set(String::new());
        adding.problem.set(None);
        let column = column.get_value();
        // At once, so that the draft never has it as a card and as a title that nobody has sent.
        adding.write(&column, String::new());
        adding.put(column, wanted);
    };
    let row = move |card: New| {
        let op = StoredValue::new(card.once.op);
        let why = Memo::new(move |_| {
            adding.cards.with(|cards| {
                let own = op.with_value(|op| cards.iter().find(|own| own.once.op == *op))?;
                match &own.way {
                    Way::Failed(why) => Some(why.clone()),
                    _ => None,
                }
            })
        });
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
                        <button
                            class="link"
                            type="button"
                            on:click=move |_| adding.retry(&op.get_value())
                        >
                            "Try again"
                        </button>
                        <button
                            class="link"
                            type="button"
                            on:click=move |_| adding.drop(&op.get_value())
                        >
                            "Discard"
                        </button>
                    </div>
                </Show>
            </li>
        }
    };
    let coming = Memo::new(move |_| column.with_value(|column| adding.shown(column)));
    view! {
        <div class="new-card">
            <Show when=move || coming.with(|cards| !cards.is_empty())>
                <ul role="list" aria-label="Cards on their way">
                    <For each=move || coming.get() key=|card| card.once.op.clone() children=row />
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
                    <form on:submit=add>
                        <TextField label="Title of the new card" value=title node />
                        <p class="problem" role="alert">
                            {move || problem.get()}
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
