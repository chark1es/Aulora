//! Who has a card, how it stands, and what it points to.
use crate::{
    card::Whole,
    tile::{date, priority_name},
    tools::{Tool, dialog},
};
use aulora_api::{
    Id,
    access::Addon,
    attachments::Place,
    board::{
        AttachFile, Card, DetachFile, GithubTarget, Label, Link, LinkKind, MAX_FILES, Priority,
        StartTimer, StopTimer, github_link,
    },
};
use aulora_client_board::{
    Change,
    day::{day_of, due_on, start_of},
    links, tracked_ms,
};
use aulora_web_attachments::{Arrived, Pick, Tray, attached};
use aulora_web_client::page_of;
use aulora_web_connections::Picks;
use aulora_web_identity::run;
use aulora_web_shell::{Part, Route, Shell, piece};
use aulora_web_ui::{Choice, Dialog, For, Show, TextField, Toggle, decimal, empties, fresh_id};
use aulora_web_workspace::{choose_people, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::{collections::BTreeSet, time::Duration};
use web_sys::HtmlInputElement;

/// The clock on a card shows minutes.
const TICK: Duration = Duration::from_secs(10);

const PRIORITIES: [(&str, Priority); 5] = [
    ("none", Priority::None),
    ("low", Priority::Low),
    ("medium", Priority::Medium),
    ("high", Priority::High),
    ("urgent", Priority::Urgent),
];

/// `1 h 20 min`.
fn spent(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// One part of the card, which changes only when that part does.
fn part<T: PartialEq + Default + Send + Sync + 'static>(
    whole: Whole,
    read: fn(&Card) -> T,
) -> Memo<T> {
    Memo::new(move |_| {
        whole
            .card
            .with(|card| card.as_ref().map(read).unwrap_or_default())
    })
}

#[component]
pub fn Facts(whole: Whole) -> impl IntoView {
    let may = Memo::new(move |_| whole.may_edit());
    let priority = part(whole, |card| card.summary.priority);
    let start = part(whole, |card| card.summary.start_at);
    let due = part(whole, |card| card.summary.due_at);
    let estimate = part(whole, |card| card.summary.estimate_minutes);
    let options = PRIORITIES.map(|(id, one)| (id.to_owned(), priority_name(one).to_owned()));
    let options = StoredValue::new(options.to_vec());
    let chosen = Signal::derive(move || {
        let now = priority.get();
        let own = PRIORITIES.iter().find(|(_, one)| *one == now);
        own.map_or("none", |(id, _)| *id).to_owned()
    });
    let choose = Callback::new(move |id: String| {
        if let Some((_, one)) = PRIORITIES.iter().find(|(own, _)| *own == id) {
            whole.apply(Change::Priority(*one));
        }
    });
    let minutes = Signal::derive(move || {
        let now = estimate.get();
        now.map(decimal).unwrap_or_default()
    });
    // Someone who types a year passes through years like 202.
    let set = move |day: &str, at: Option<i64>, change: fn(Option<i64>) -> Change| {
        if day.is_empty() || at.is_some_and(|at| at >= 0) {
            whole.apply(change(at));
        }
    };
    let begins = Callback::new(move |day: String| set(&day, start_of(&day), Change::Start));
    let ends = Callback::new(move |day: String| set(&day, due_on(&day), Change::Due));
    let lasts = Callback::new(move |text: String| {
        // Rust's own reader brings 13 kB of tables that nothing else here needs.
        let wanted = js_sys::Number::parse_float(&text);
        whole.apply(Change::Estimate(wanted.is_finite().then_some(wanted)));
    });
    let day =
        |at: Memo<Option<i64>>| Signal::derive(move || at.get().map(day_of).unwrap_or_default());
    // For whoever can only look.
    let shown = move || {
        let mut facts = vec![];
        if priority.get() != Priority::None {
            facts.push(format!("Priority: {}", priority_name(priority.get())));
        }
        facts.extend(start.get().map(|at| format!("Starts {}", date(at))));
        facts.extend(due.get().map(|at| format!("Due {}", date(at))));
        facts.extend(
            estimate
                .get()
                .map(|minutes| format!("Estimate: {}", spent(minutes as i64))),
        );
        facts
            .into_iter()
            .map(|fact| view! { <li>{fact}</li> })
            .collect_view()
    };
    view! {
        <Show
            when=move || may.get()
            fallback=move || {
                view! {
                    <ul role="list" class="stack" aria-label="About this card">
                        {shown}
                    </ul>
                }
            }
        >
            <div class="facts">
                <Choice
                    label="Priority"
                    options=options.get_value()
                    value=chosen
                    on_change=choose
                />
                <Fact label="Start" kind="date" now=day(start) on_change=begins />
                <Fact label="Due" kind="date" now=day(due) on_change=ends />
                <Fact label="Estimate in minutes" kind="number" now=minutes on_change=lasts />
            </div>
        </Show>
    }
}

/// A field that is saved when someone has finished with it.
#[component]
fn Fact(
    label: &'static str,
    kind: &'static str,
    now: Signal<String>,
    on_change: Callback<String>,
) -> impl IntoView {
    let id = fresh_id("fact");
    let input = |event: &web_sys::Event| event_target::<HtmlInputElement>(event);
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <input
                id=id
                type=kind
                min="0"
                autocomplete="off"
                prop:value=move || now.get()
                on:change=move |event| {
                    let text = event_target_value(&event);
                    if !text.is_empty() {
                        on_change.run(text);
                    }
                }
                on:blur=move |event| {
                    // Half a date is empty too, and so is one while it is typed.
                    let field = input(&event);
                    if !field.value().is_empty() || now.with_untracked(String::is_empty) {
                        return;
                    }
                    if field.validity().bad_input() {
                        field.set_value(&now.get_untracked());
                    } else {
                        on_change.run(String::new());
                    }
                }
            />
        </div>
    }
}

/// Who works on the card.
#[component]
pub fn People(whole: Whole) -> impl IntoView {
    let on_it = part(whole, |card| card.summary.assignees.clone());
    let may = Memo::new(move |_| whole.may_edit());
    let choosing = RwSignal::new(false);
    let heading = fresh_id("people");
    let me = whole.open.shell.user();
    let mine = Memo::new(move |_| on_it.with(|all| me.get().is_some_and(|me| all.contains(&me))));
    view! {
        <section aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"People"</h3>
            <Show when=move || on_it.with(Vec::is_empty)>
                <p class="hint">"Nobody has this card."</p>
            </Show>
            <ul role="list" class="marks" aria-labelledby=heading.clone()>
                <For each=move || on_it.get() key=Clone::clone let(user)>
                    {
                        let href = Route::Person(user.clone()).to_string();
                        view! {
                            <li>
                                <a class="name" href=href>
                                    {move || workspace().name(&user)}
                                </a>
                            </li>
                        }
                    }
                </For>
            </ul>
            <Show when=move || may.get()>
                <div class="actions">
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            if let Some(me) = me.get_untracked() {
                                whole.apply(Change::Person(me, !mine.get_untracked()));
                            }
                        }
                    >
                        {move || if mine.get() { "Take me off" } else { "Take this card" }}
                    </button>
                    <button
                        class="button"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| choosing.set(true)
                    >
                        "Choose people"
                    </button>
                </div>
            </Show>
            {dialog(
                whole.open,
                choosing,
                Tool::People {
                    whole,
                    on_it,
                    open: choosing,
                },
            )}
        </section>
    }
}

/// Loaded with the first use, as [`LabelsDialog`] is: see `tools.rs`.
#[component]
pub fn PeopleDialog(whole: Whole, on_it: Memo<Vec<Id>>, open: RwSignal<bool>) -> impl IntoView {
    view! {
        <Dialog open title="Who works on this card?">
            <Chooser whole on_it />
        </Dialog>
    }
}

/// Only its members can have the cards of a private board.
#[component]
fn Chooser(whole: Whole, on_it: Memo<Vec<Id>>) -> impl IntoView {
    let members = Memo::new(move |_| {
        whole
            .open
            .read(|live| live.board().private.then(|| live.board().members.clone()))
            .flatten()
    });
    let shared = Memo::new(move |_| {
        members.with(|all| workspace().shared_names(all.as_deref().unwrap_or_default()))
    });
    let toggle = move |user: Id| {
        let (own, named) = (user.clone(), user.clone());
        view! {
            <li>
                <Toggle
                    label=Signal::derive(move || {
                        shared.with(|shared| workspace().told_apart(&named, shared))
                    })
                    checked=Signal::derive(move || on_it.with(|all| all.contains(&own)))
                    on_change=Callback::new(move |on| {
                        whole.apply(Change::Person(user.clone(), on));
                    })
                />
            </li>
        }
    };
    let list = move |people: Vec<Id>| {
        view! {
            <ul role="list" class="choices-list" aria-label="People">
                {people.into_iter().map(toggle).collect_view()}
            </ul>
        }
    };
    // The picker keeps a choice. What differs from the card is a change.
    let now = on_it.with_untracked(|all| all.iter().cloned().collect::<BTreeSet<Id>>());
    let chosen = RwSignal::new(now);
    Effect::new(move |before: Option<BTreeSet<Id>>| {
        let now = chosen.get();
        if let Some(before) = before {
            for user in now.symmetric_difference(&before) {
                whole.apply(Change::Person(user.clone(), now.contains(user)));
            }
        }
        now
    });
    move || match members.get() {
        Some(people) => list(people).into_any(),
        None => choose_people(chosen, true),
    }
}

#[component]
pub fn Labels(whole: Whole) -> impl IntoView {
    let on_it = part(whole, |card| card.summary.labels.clone());
    let may = Memo::new(move |_| whole.may_edit());
    let choosing = RwSignal::new(false);
    let all = Memo::new(move |_| {
        let labels = whole.open.read(|live| live.board().labels.clone());
        labels.unwrap_or_default()
    });
    let shown = move || {
        let mut labels = all.get();
        labels.retain(|label| on_it.with(|own| own.contains(&label.id)));
        labels
            .into_iter()
            .map(|label| {
                view! {
                    <li class="tag label" style=("--label", label.color)>
                        {label.name}
                    </li>
                }
            })
            .collect_view()
    };
    let heading = fresh_id("labels");
    view! {
        <Show when=move || !all.with(Vec::is_empty)>
            <section aria-labelledby=heading.clone()>
                <h3 id=heading.clone()>"Labels"</h3>
                <ul role="list" class="labels" aria-labelledby=heading.clone()>
                    {shown}
                </ul>
                <Show when=move || may.get()>
                    <button
                        class="button"
                        type="button"
                        aria-haspopup="dialog"
                        on:click=move |_| choosing.set(true)
                    >
                        "Choose labels"
                    </button>
                </Show>
            </section>
        </Show>
        {dialog(
            whole.open,
            choosing,
            Tool::Labels {
                whole,
                on_it,
                all,
                open: choosing,
            },
        )}
    }
}

#[component]
pub fn LabelsDialog(
    whole: Whole,
    on_it: Memo<Vec<String>>,
    all: Memo<Vec<Label>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <Dialog open title="Labels of this card">
            <For
                each=move || all.get()
                key=|label| (label.id.clone(), label.name.clone())
                let(label)
            >
                {
                    let own = label.id.clone();
                    view! {
                        <Toggle
                            label=label.name
                            checked=Signal::derive(move || on_it.with(|all| all.contains(&own)))
                            on_change=Callback::new(move |on| {
                                whole.apply(Change::Label(label.id.clone(), on));
                            })
                        />
                    }
                }
            </For>
        </Dialog>
    }
}

/// How long people worked on it. Everyone has one clock for all boards.
#[component]
pub fn Clock(whole: Whole) -> impl IntoView {
    let shell = whole.open.shell;
    let timer = Memo::new(move |_| {
        let card = whole.card.get();
        card.map(|card| card.summary.timer)
    });
    let now = RwSignal::new(shell.live().server_time());
    Effect::new(move |_| {
        timer.with(|_| ());
        now.set(shell.live().server_time());
    });
    let ticking = set_interval_with_handle(
        move || {
            let runs = |timer: &Option<aulora_api::board::Timer>| {
                timer.as_ref().is_some_and(|timer| timer.running.is_some())
            };
            if timer.try_with_untracked(runs) == Some(true) {
                now.set(shell.live().server_time());
            }
        },
        TICK,
    )
    .ok();
    on_cleanup(move || {
        if let Some(ticking) = ticking {
            ticking.clear();
        }
    });
    let running = Memo::new(move |_| {
        timer.with(|timer| {
            let running = timer.as_ref()?.running.as_ref()?;
            Some(running.user.clone())
        })
    });
    let time = move || {
        let tracked = timer.with(|timer| {
            timer
                .as_ref()
                .map_or(0, |timer| tracked_ms(timer, now.get()))
        });
        spent(tracked / 60_000)
    };
    let starts = Memo::new(move |_| {
        running.with(Option::is_none) && whole.may(|rights, card| rights.start_timer(card).is_ok())
    });
    let stops = Memo::new(move |_| {
        running.with(Option::is_some) && whole.may(|rights, card| rights.stop_timer(card).is_ok())
    });
    let heading = fresh_id("clock");
    view! {
        <section aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Time"</h3>
            <p>
                {time}
                {move || {
                    running
                        .get()
                        .map(|user| format!(". The clock runs for {}.", workspace().name(&user)))
                }}
            </p>
            <Show when=move || starts.get()>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        run(shell, StartTimer { card: whole.id.get_value() }, |()| {});
                    }
                >
                    "Start the clock"
                </button>
            </Show>
            <Show when=move || stops.get()>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        run(shell, StopTimer { card: whole.id.get_value() }, |()| {});
                    }
                >
                    "Stop the clock"
                </button>
            </Show>
        </section>
    }
}

/// `acme/app #12`, or the address if it is none of these.
fn github_name(url: &str) -> String {
    let Some(link) = github_link(url) else {
        return url.to_owned();
    };
    match link.target {
        GithubTarget::Repository => link.repository.to_owned(),
        GithubTarget::Issue(number) => format!("{} #{number}", link.repository),
        GithubTarget::Pull(number) => format!("{} pull request #{number}", link.repository),
    }
}

/// What it points to, and where that is, as far as this page knows. What the
/// reader may not see keeps this name.
fn target(link: &Link) -> (String, Option<Route>) {
    let id = link.id.clone();
    match link.kind {
        LinkKind::Channel => {
            let name = workspace().channel(&id).and_then(|channel| channel.name);
            let name = name.map_or("A channel".into(), |name| format!("#{name}"));
            (name, Some(Route::Channel(id)))
        }
        LinkKind::Message => {
            let route = link.within.clone().map(|channel| Route::Message {
                channel,
                message: id,
            });
            ("A message".into(), route)
        }
        LinkKind::Meeting => ("A meeting".into(), Some(Route::Meeting(id))),
        LinkKind::Note => ("A note".into(), Some(Route::Note(id))),
        // Its address needs its board: see `look_up`.
        LinkKind::Card => ("Another card".into(), None),
        LinkKind::Drive => ("A file".into(), Some(Route::File(id))),
    }
}

/// The title, and an address that the link itself doesn't give. The server
/// answers only for what the reader may see.
async fn look_up(shell: Shell, link: Link) -> Option<(String, Option<Route>)> {
    let (name, args) = links::question(&link)?;
    let answer = shell.http().ask_as(name, args).await.ok()?;
    let route = links::board(&answer)
        .filter(|_| link.kind == LinkKind::Card)
        .map(|board| Route::Card {
            board,
            card: link.id,
        });
    let title = links::title(link.kind, &answer).unwrap_or_default();
    Some((title, route))
}

#[component]
pub fn Links(whole: Whole) -> impl IntoView {
    let github = part(whole, |card| card.github_links.clone());
    let links = part(whole, |card| card.links.clone());
    let may = Memo::new(move |_| whole.may_edit());
    let address = RwSignal::new(String::new());
    let wrong = RwSignal::new(false);
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let url = address.get_untracked().trim().to_owned();
        wrong.set(github_link(&url).is_none());
        if wrong.get_untracked() {
            return;
        }
        let empty = empties(address);
        spawn_local(async move {
            match whole.tried(Change::GithubLink(url, true)).await {
                Ok(()) => empty(),
                Err(why) => whole.open.shell.tell(why),
            }
        });
    };
    let choosing = RwSignal::new(false);
    let picks = move || {
        let about = workspace().about();
        about.with(|about| {
            let about = about.as_ref();
            about.is_some_and(|about| about.addons.contains(&Addon::Github))
        })
    };
    let remove = move |name: Signal<String>, change: Change| {
        let change = StoredValue::new(change);
        view! {
            <Show when=move || may.get()>
                <button
                    class="link"
                    type="button"
                    aria-label=move || format!("Remove the link to {}", name.get())
                    on:click=move |_| whole.apply(change.get_value())
                >
                    "Remove"
                </button>
            </Show>
        }
    };
    let on_github = move |url: String| {
        let name = github_name(&url);
        view! {
            <li class="row">
                {match page_of(url.clone()) {
                    Some(url) => {
                        view! {
                            <a href=url target="_blank" rel="noopener noreferrer">
                                {name.clone()}
                            </a>
                        }
                            .into_any()
                    }
                    None => name.clone().into_any(),
                }}
                {remove(Signal::stored(name), Change::GithubLink(url, false))}
            </li>
        }
    };
    let inside = move |link: Link| {
        let known = StoredValue::new(link.clone());
        let found = RwSignal::new(None::<(String, Option<Route>)>);
        let asked = link.clone();
        spawn_local(async move {
            if let Some(answer) = look_up(whole.open.shell, asked).await {
                found.try_set(Some(answer));
            }
        });
        let target = Memo::new(move |_| {
            let (name, route) = known.with_value(target);
            match found.get() {
                // One that can't be read has no title.
                Some((title, better)) => {
                    let title = if title.is_empty() { name } else { title };
                    (title, better.or(route))
                }
                None => (name, route),
            }
        });
        let name = Signal::derive(move || target.with(|(name, _)| name.clone()));
        view! {
            <li class="row">
                {move || match target.with(|(_, route)| route.clone()) {
                    Some(route) => {
                        view! { <a href=route.to_string()>{move || name.get()}</a> }.into_any()
                    }
                    None => view! { <span>{move || name.get()}</span> }.into_any(),
                }}
                {remove(name, Change::Link(link, false))}
            </li>
        }
    };
    let none = move || !may.get() && github.with(Vec::is_empty) && links.with(Vec::is_empty);
    let heading = fresh_id("links");
    view! {
        <Show when=move || !none()>
            <section aria-labelledby=heading.clone()>
                <h3 id=heading.clone()>"Links"</h3>
                <ul role="list" class="rows" aria-labelledby=heading.clone()>
                    {move || github.get().into_iter().map(on_github).collect_view()}
                    <For
                        each=move || links.get()
                        key=|link| (link.kind as u8, link.id.clone())
                        children=inside
                    />
                </ul>
                <Show when=move || may.get()>
                    <form class="inline" on:submit=add>
                        <TextField label="Address on GitHub" value=address required=false />
                        <button class="button" type="submit">
                            "Link it"
                        </button>
                    </form>
                    <Show when=picks>
                        <button
                            class="button"
                            type="button"
                            aria-haspopup="dialog"
                            on:click=move |_| choosing.set(true)
                        >
                            "Choose from GitHub"
                        </button>
                    </Show>
                    <p class="problem" role="alert">
                        {move || {
                            wrong
                                .get()
                                .then_some(
                                    "Use the address of a repository, an issue or a pull request on github.com.",
                                )
                        }}
                    </p>
                </Show>
            </section>
        </Show>
        {dialog(
            whole.open,
            choosing,
            Tool::Github {
                whole,
                open: choosing,
            },
        )}
    }
}

/// Issues and pull requests to link. `picker` is GitHub's part for choosing one.
#[component]
pub fn GithubDialog(whole: Whole, open: RwSignal<bool>, picker: Part) -> impl IntoView {
    let picked = Callback::new(move |url: String| {
        open.set(false);
        whole.apply(Change::GithubLink(url, true));
    });
    let choose = move || {
        provide_context(Picks(picked));
        piece(whole.open.shell, picker, "stack")
    };
    view! {
        <Dialog open title="Choose from GitHub">
            {choose()}
        </Dialog>
    }
}

/// The files on a card. Each is on it as soon as it has arrived.
#[component]
pub fn Files(whole: Whole) -> impl IntoView {
    let shell = whole.open.shell;
    let ids = part(whole, |card| card.files.clone());
    let any = Memo::new(move |_| ids.with(|ids| !ids.is_empty()));
    let may = Memo::new(move |_| whole.may_edit());
    let adds = Memo::new(move |_| whole.may(|rights, card| rights.attach(card).is_ok()));
    let add = Callback::new(move |file: Arrived| {
        let (card, file) = (whole.id.get_value(), file.id);
        run(shell, AttachFile { card, file }, |()| {});
    });
    let remove = Callback::new(move |file: Id| {
        let card = whole.id.get_value();
        run(shell, DetachFile { card, file }, |()| {});
    });
    let board = whole
        .card
        .with_untracked(|card| card.as_ref().map(|card| card.board.clone()));
    let tray = Tray::new(board.map_or(Place::Own, Place::Board), MAX_FILES, Some(add));
    let heading = fresh_id("files");
    view! {
        <Show when=move || any.get() || adds.get()>
            <section
                aria-labelledby=heading.clone()
                on:drop=move |event| {
                    if adds.get_untracked() {
                        tray.dropped(&event);
                    }
                }
            >
                <h3 id=heading.clone()>"Files"</h3>
                {move || any.get().then(|| attached(ids.into(), may.get().then_some(remove)))}
                {tray.draw()} <Show when=move || adds.get()>
                    <Pick tray />
                </Show>
            </section>
        </Show>
    }
}
