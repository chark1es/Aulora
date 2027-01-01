//! What is under a message with a link to GitHub. All messages of the page share one deck, so
//! that nothing is asked twice.
use crate::{item, list::get, repository};
use aulora_api::{
    Id,
    connections::Service,
    github::{GetCards, GetPreview, Preview, Resolve, ShareLink, Shared, UnshareLink},
};
use aulora_client_connections::card::{Ask, Cards, Own, Shown, about, name, question};
use aulora_web_chat::{Linked, shared};
use aulora_web_client::{Link, page_of};
use aulora_web_connections::{links, page_owner};
use aulora_web_identity::{act, run};
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Dialog, Latest, Show};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::Cell, time::Duration};

/// Messages are drawn one after the other, and asked about together.
const TOGETHER: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
struct Deck {
    shell: Shell,
    cards: RwSignal<Cards>,
    busy: StoredValue<bool>,
    /// Changes with the account, so that a late answer isn't used for another.
    round: StoredValue<u32>,
}

thread_local! {
    static DECK: Cell<Option<Deck>> = const { Cell::new(None) };
}

fn deck() -> Deck {
    if let Some(deck) = DECK.get() {
        return deck;
    }
    let (shell, owner) = page_owner();
    let deck = owner.with(|| Deck::new(shell));
    DECK.set(Some(deck));
    deck
}

impl Deck {
    fn new(shell: Shell) -> Self {
        let deck = Self {
            shell,
            cards: RwSignal::new(Cards::default()),
            busy: StoredValue::new(false),
            round: StoredValue::new(0),
        };
        let user = shell.account();
        let user = Memo::new(move |_| user.get());
        Effect::new(move |_| {
            user.with(|_| ());
            deck.round.update_value(|round| *round += 1);
            deck.busy.set_value(false);
            deck.cards.set(Cards::default());
        });
        let grant = Memo::new(move |_| links().grant(Service::Github));
        Effect::new(move |_| {
            grant.with(|_| ());
            deck.cards.update(Cards::stranger);
            deck.go();
        });
        let link = shell.link();
        Effect::new(move |_| {
            if link.get() == Link::Online {
                deck.cards.update(Cards::again);
                deck.go();
            }
        });
        Effect::new(move |_| {
            if let Some(message) = shared().get() {
                deck.cards.update(|cards| cards.changed(&message));
                deck.go();
            }
        });
        deck
    }

    fn see(self, message: &Id, text: &str) {
        self.cards.update(|cards| cards.see(message, text));
        self.go();
    }

    /// Asks what there is to ask, one after the other.
    fn go(self) {
        if self.busy.get_value() {
            return;
        }
        self.busy.set_value(true);
        let round = self.round.get_value();
        set_timeout(
            move || {
                spawn_local(async move {
                    while self.round.get_value() == round {
                        let connected = links().grant_untracked(Service::Github).is_some();
                        let ask = self
                            .cards
                            .try_update(|cards| cards.ask(connected))
                            .flatten();
                        let Some(ask) = ask else {
                            self.busy.set_value(false);
                            return;
                        };
                        self.answer(ask, round).await;
                    }
                });
            },
            TOGETHER,
        );
    }

    async fn answer(self, ask: Ask, round: u32) {
        match &ask {
            Ask::Cards(messages) => {
                let question = GetCards {
                    messages: messages.clone(),
                };
                let found = self.shell.http().ask(&question).await;
                if self.round.get_value() != round {
                    return;
                }
                self.cards.update(|cards| match found {
                    Ok(found) => cards.cards(messages, found),
                    Err(_) => cards.failed(ask.clone()),
                });
            }
            Ask::Resolve(urls) => {
                let grant = links().grant_untracked(Service::Github);
                let found = get(self.shell, &Resolve { urls: urls.clone() }).await;
                // What another account saw is nobody's business here.
                let same = links().grant_untracked(Service::Github) == grant;
                if self.round.get_value() != round || !same {
                    return;
                }
                self.cards.update(|cards| match found {
                    Ok(found) => cards.resolved(found),
                    Err(_) => cards.failed(ask.clone()),
                });
            }
        }
    }
}

/// The page in Aulora, which shows what the reader's own account sees.
fn inside(shared: &Shared) -> Option<Route> {
    let place = name(&shared.url)?;
    match (place.split_once('#'), shared.kind) {
        (Some((repository, number)), Some(kind)) => item(repository, kind, number.parse().ok()?),
        _ => repository(&place),
    }
}

fn shown(shared: &Shared, by_author: bool, connected: bool) -> AnyView {
    let place = name(&shared.url).unwrap_or_default();
    let to = inside(shared).filter(|_| connected);
    let title = shared.title.clone();
    let link = match to {
        Some(to) => view! { <a href=to.to_string()>{title}</a> }.into_any(),
        None => match page_of(shared.url.clone()) {
            Some(url) => view! {
                <a href=url target="_blank" rel="noreferrer">
                    {title}
                </a>
            }
            .into_any(),
            None => title.into_any(),
        },
    };
    let who = (!by_author).then_some(" · Only you see this, with your account");
    view! {
        <li class="github-card">
            {link} <span class="hint">{place} " · " {about(shared)} {who}</span>
        </li>
    }
    .into_any()
}

/// Under one message, from the context that the chat gives.
pub fn cards(shell: Shell) -> AnyView {
    let Some(Linked { message }) = use_context::<Linked>() else {
        return ().into_any();
    };
    let deck = deck();
    let text = Memo::new(move |_| {
        message.with(|one| {
            let text = one.body.clone().filter(|_| one.deleted_at.is_none());
            (one.id.clone(), text.unwrap_or_default())
        })
    });
    Effect::new(move |_| text.with(|(id, text)| deck.see(id, text)));
    let id = Memo::new(move |_| text.with(|(id, _)| id.clone()));
    let connected = Memo::new(move |_| links().grant(Service::Github).is_some());
    // The deck changes with every answer, and most of them are about other messages.
    let found = Memo::new(move |_| {
        let one = |one: Shown<'_>| (one.shared.clone(), one.by_author);
        deck.cards.with(|cards| {
            id.with(|id| cards.of(id))
                .into_iter()
                .map(one)
                .collect::<Vec<_>>()
        })
    });
    let rows = move || {
        let connected = connected.get();
        found.with(|all| {
            let rows = all.iter();
            let rows = rows.map(|(one, by_author)| shown(one, *by_author, connected));
            (!all.is_empty()).then(|| {
                view! {
                    <ul role="list" class="github-cards" aria-label="From GitHub">
                        {rows.collect_view()}
                    </ul>
                }
            })
        })
    };
    let user = shell.user();
    let own = Memo::new(move |_| {
        let author = message.with(|one| one.author.clone());
        connected.get() && user.get().as_ref() == Some(&author)
    });
    let asking = RwSignal::new(false);
    let preview = RwSignal::new(None::<Preview>);
    let problem = RwSignal::new(None::<String>);
    // The dialog is about one link at a time, and a message can have several. So the answer about
    // one that was closed, or about another link, is never shown, and nobody can agree to it.
    let asked = Latest::default();
    let sharing = RwSignal::new(false);
    let ask = move |url: String| {
        let own = asked.begin();
        sharing.set(false);
        preview.set(None);
        problem.set(None);
        asking.set(true);
        spawn_local(async move {
            let found = get(shell, &GetPreview { url }).await;
            if !asked.is_last(own) {
                return;
            }
            match found {
                Ok(found) => {
                    preview.try_set(Some(found));
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    Effect::new(move |_| {
        if !asking.get() {
            asked.begin();
            preview.set(None);
            problem.set(None);
        }
    });
    let mine = Memo::new(move |_| deck.cards.with(|cards| id.with(|id| cards.own(id))));
    let choices = move || {
        if !own.get() {
            return None;
        }
        let links = mine.get();
        let choice = |one: Own| {
            let place = name(&one.url).unwrap_or_default();
            let (words, spoken) = if one.shared {
                (
                    "Hide the title",
                    format!("Hide the title of {place} from others"),
                )
            } else {
                (
                    "Show others the title",
                    format!("Show others the title of {place}"),
                )
            };
            let press = move |_| {
                if one.shared {
                    let (message, url) = (id.get_untracked(), one.url.clone());
                    run(shell, UnshareLink { message, url }, |()| {});
                } else {
                    ask(one.url.clone());
                }
            };
            view! {
                <button class="link" type="button" aria-label=spoken on:click=press>
                    {words}
                </button>
            }
        };
        Some(view! { <div class="actions">{links.into_iter().map(choice).collect_view()}</div> })
    };
    let share = move |_| {
        let Some(found) = preview.get_untracked() else {
            return;
        };
        let command = ShareLink {
            message: id.get_untracked(),
            preview: found.id,
        };
        let own = asked.begin();
        sharing.set(true);
        spawn_local(async move {
            let is_shared = act(shell, &command).await.is_some();
            // By now the dialog can be about another link.
            if asked.is_last(own) {
                sharing.set(false);
                if is_shared {
                    asking.set(false);
                }
            }
        });
    };
    let words = move || {
        let found = preview
            .get()
            .map(|found| question(&found, "Everyone who can read this"));
        found
            .or_else(|| problem.get())
            .unwrap_or_else(|| "Asking GitHub…".into())
    };
    view! {
        {rows}
        {choices}
        <Show when=move || own.get()>
            <Dialog open=asking title="Show others the title?">
                <p role="status">{words}</p>
                <div class="actions">
                    <button
                        class="button primary"
                        type="button"
                        disabled=move || sharing.get() || preview.with(Option::is_none)
                        on:click=share
                    >
                        "Show it"
                    </button>
                </div>
            </Dialog>
        </Show>
    }
    .into_any()
}
