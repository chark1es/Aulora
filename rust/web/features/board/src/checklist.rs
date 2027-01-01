//! What has to be done on a card, line by line.
use crate::{
    card::Whole,
    tools::{Tool, dialog},
    words::{LineForm, Lost, forget_line, item_slot, lost_lines},
};
use aulora_api::{
    board::{Card, ChecklistItem},
    decode,
};
use aulora_client_board::{Change, ItemChange, Writing};
use aulora_web_client::new_id;
use aulora_web_ui::{Dialog, For, Show, TextField, Toggle, icon, icons};
use aulora_web_workspace::copy;
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};

#[component]
pub fn Checklist(whole: Whole) -> impl IntoView {
    let items = Memo::new(move |_| {
        whole
            .card
            .with(|card| card.as_ref().map(|card| card.checklist.clone()))
            .unwrap_or_default()
    });
    let may = Memo::new(move |_| whole.may_edit());
    let changing = RwSignal::new(None::<String>);
    let open = RwSignal::new(false);
    let heading = aulora_web_ui::fresh_id("checklist");
    let count = move || {
        items.with(|items| match items.len() {
            0 => String::new(),
            all => {
                let done = items.iter().filter(|item| item.done).count();
                format!(" {done} of {all} done")
            }
        })
    };
    let row = move |item: ChecklistItem| {
        let id = StoredValue::new(item.id);
        let own = Memo::new(move |_| {
            items
                .with(|items| id.with_value(|id| items.iter().find(|item| item.id == *id).cloned()))
        });
        let text = move || own.with(|own| own.as_ref().map(|own| own.text.clone()));
        let done = Signal::derive(move || own.with(|own| own.as_ref().is_some_and(|own| own.done)));
        view! {
            <li class="item" class:done=done>
                <Toggle
                    label=Signal::derive(move || text().unwrap_or_default())
                    checked=done
                    disabled=Signal::derive(move || !may.get())
                    on_change=Callback::new(move |done| {
                        let id = id.get_value();
                        whole.apply(Change::Item(ItemChange::Tick { id, done }));
                    })
                />
                <Show when=move || may.get()>
                    <button
                        class="more"
                        type="button"
                        aria-haspopup="dialog"
                        aria-label=move || format!("Actions for {}", text().unwrap_or_default())
                        on:click=move |_| {
                            changing.set(Some(id.get_value()));
                            open.set(true);
                        }
                    >
                        {icon(icons::MORE)}
                    </button>
                </Show>
            </li>
        }
    };
    view! {
        <section aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Checklist" <span class="hint">{count}</span></h3>
            <ul role="list" class="checklist" aria-labelledby=heading.clone()>
                <For each=move || items.get() key=|item| item.id.clone() children=row />
            </ul>
            <LostLines whole changing />
            <Show when=move || may.get()>
                <NewItem whole />
            </Show>
            {dialog(
                whole.open,
                open,
                Tool::Item {
                    whole,
                    items,
                    changing,
                    open,
                },
            )}
        </section>
    }
}

/// What somebody wrote in a line that someone else has removed since, until they have decided about
/// it. Its own form is gone with the line.
#[component]
fn LostLines(
    whole: Whole,
    /// The line whose form is open. That one says by itself that the line is gone.
    changing: RwSignal<Option<String>>,
) -> impl IntoView {
    let shell = whole.open.shell;
    // Without what is on its way: a line that this person removes can still come back.
    let held = Memo::new(move |_| {
        whole.held(|card| {
            let all = card.checklist.iter().map(|item| item.id.clone());
            Some(all.collect::<Vec<_>>())
        })
    });
    let (link, dropped) = (shell.link(), RwSignal::new(0_u32));
    let lost = Memo::new(move |_| {
        // The store can open late, and has other words once a form has closed.
        link.track();
        dropped.track();
        let open = changing.get();
        let Some(held) = held.get() else {
            return vec![];
        };
        let has = |id: &str| open.as_deref() == Some(id) || held.iter().any(|own| own == id);
        lost_lines(whole, has)
    });
    let row = move |one: Lost| {
        let text = StoredValue::new(one.text.clone());
        let label = |words: &str| format!("{words}: {}", one.text);
        let (copies, drops) = (label("Copy"), label("Discard"));
        let item = one.item;
        view! {
            <li class="tile coming">
                <span>{one.text}</span>
                <span class="hint">"Someone has removed the line in which you wrote this."</span>
                <div class="actions">
                    <button
                        class="link"
                        type="button"
                        aria-label=copies
                        on:click=move |_| copy(shell, text.get_value())
                    >
                        "Copy"
                    </button>
                    <button
                        class="link"
                        type="button"
                        aria-label=drops
                        on:click=move |_| {
                            forget_line(whole, &item);
                            dropped.update(|n| *n = n.wrapping_add(1));
                        }
                    >
                        "Discard"
                    </button>
                </div>
            </li>
        }
    };
    view! {
        <Show when=move || !lost.with(Vec::is_empty)>
            <ul role="list" class="stack" aria-label="Changes to lines that are gone">
                <For
                    each=move || lost.get()
                    key=|one| (one.item.clone(), one.text.clone())
                    children=row
                />
            </ul>
        </Show>
    }
}

/// A line that the server doesn't have yet, as far as this page knows.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Line {
    /// The item gets it, so the same line is never added twice.
    id: String,
    text: String,
    /// Why it wasn't added. Nothing while it is on its way.
    why: Option<String>,
}

/// What the field has: the next line, or one that the server refused.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Typed {
    /// The line gets it when it is sent. It is stored with the first letter. So if this browser
    /// can't keep any more that the line was sent, the next page still knows what became of it. A
    /// draft from before there was one has none.
    #[serde(default)]
    id: String,
    text: String,
    why: Option<String>,
}

/// All of them as a draft of the card, so that none is lost with the page or the card.
#[derive(Default, Serialize, Deserialize)]
struct Lines {
    lines: Vec<Line>,
    #[serde(default)]
    typed: Typed,
    /// For whoever loses the card: see `Draft::named`.
    words: String,
}

const UNSURE: &str = "The page was closed before the server had this.";
const EARLIER: &str = "You wrote this earlier, and it wasn't added.";

impl Lines {
    fn stored(lines: &[Line], typed: Typed) -> String {
        let is_typed = !typed.text.trim().is_empty();
        if lines.is_empty() && !is_typed {
            return String::new();
        }
        let words = lines.iter().map(|line| line.text.as_str());
        let words = words.chain(is_typed.then_some(typed.text.as_str()));
        let all = Self {
            words: words.collect::<Vec<_>>().join("\n"),
            lines: lines.to_vec(),
            typed,
        };
        serde_json::to_string(&all).unwrap_or_default()
    }

    /// What an earlier page left, or this card before it was closed. Nobody waits for an answer
    /// about the lines any more.
    fn restored(draft: &str) -> (Vec<Line>, Typed) {
        let Self {
            mut lines, typed, ..
        } = decode(draft.as_bytes()).unwrap_or_default();
        for line in &mut lines {
            line.why.get_or_insert_with(|| UNSURE.into());
        }
        (lines, typed)
    }
}

/// The field is free at once for the next line. One that the server refuses comes back.
#[component]
fn NewItem(whole: Whole) -> impl IntoView {
    let draft = whole.draft("lines", "Checklist of", Some("words"));
    let (text, problem) = (RwSignal::new(String::new()), RwSignal::new(None::<String>));
    let lines = RwSignal::new(Vec::<Line>::new());
    // Of the line in the field.
    let next = RwSignal::new(new_id().to_string());
    // What an earlier page left in the field, or what came back into it. The server can have it
    // under the ID of this line.
    let before = StoredValue::new(String::new());
    // Whether that was sent from here already.
    let tried = StoredValue::new(false);
    draft.keeps(
        move || {
            let typed = Typed {
                id: next.get(),
                text: text.get(),
                why: problem.get(),
            };
            lines.with(|lines| Lines::stored(lines, typed))
        },
        move |left| {
            let (mut left, mut typed) = Lines::restored(left);
            if typed.id.is_empty() {
                typed.id = new_id().to_string();
            }
            if text.with(String::is_empty) {
                next.set(typed.id);
                before.set_value(typed.text.clone());
                tried.set_value(typed.why.is_some());
                text.set(typed.text);
                problem.set(typed.why);
            } else if !typed.text.trim().is_empty() {
                // Something newer is in the field.
                left.push(Line {
                    id: typed.id,
                    text: typed.text,
                    why: typed.why.or_else(|| Some(EARLIER.into())),
                });
            }
            lines.update(|lines| {
                left.append(lines);
                *lines = left;
            });
        },
    );
    // The answer to one from an earlier page or form got lost, or comes with the card. Being shown
    // among the items says nothing: one that is on its way is there too, and can be refused.
    let held: Memo<Vec<String>> = Memo::new(move |_| {
        let ids = |card: &Card| Some(card.checklist.iter().map(|item| item.id.clone()).collect());
        whole.held(ids).unwrap_or_default()
    });
    Effect::new(move |_| {
        let has = |id: &String| held.with(|held| held.contains(id));
        // It was sent, and this browser has it from before that. If somebody has typed on here, that
        // is another line.
        if next.with(has) {
            next.set(new_id().to_string());
            tried.set_value(false);
            if before.with_value(|before| text.with_untracked(|text| text == before)) {
                text.set(String::new());
                problem.set(None);
            }
        }
        let is_there = |line: &Line| line.why.is_some() && has(&line.id);
        if lines.with_untracked(|lines| lines.iter().any(is_there)) {
            lines.update(|lines| lines.retain(|line| !is_there(line)));
        }
    });
    let left = move || {
        let mut left = lines.get();
        left.retain(|line| line.why.is_some());
        left
    };
    let drop = move |id: &str| lines.update(|lines| lines.retain(|own| own.id != id));
    let shell = whole.open.shell;
    let add = move |id: String, line: String| {
        let user = shell.user().get_untracked();
        spawn_local(async move {
            let change = ItemChange::Add {
                id: id.clone(),
                text: line.clone(),
            };
            let done = whole.tried(Change::Item(change)).await;
            let is_free = text.try_with_untracked(String::is_empty);
            let Err(why) = done else {
                if is_free.is_some() {
                    drop(&id);
                }
                return;
            };
            match is_free {
                Some(true) => {
                    // With its ID: nobody knows for certain that the server doesn't have it. If it
                    // does, the card says so, and sending it again adds no second one.
                    before.set_value(line.clone());
                    tried.set_value(true);
                    next.set(id.clone());
                    text.set(line);
                    problem.set(Some(why));
                    drop(&id);
                }
                Some(false) => lines.update(|lines| {
                    if let Some(own) = lines.iter_mut().find(|own| own.id == id) {
                        own.why = Some(why);
                    }
                }),
                // The card is closed, and this with it.
                None if shell.user().get_untracked() == user => {
                    shell.tell(format!("“{line}” wasn't added to the checklist. {why}"));
                }
                // Somebody else is here now.
                None => {}
            }
        });
    };
    shell.protect(Signal::derive(move || {
        !lines.with(Vec::is_empty) || !text.with(String::is_empty)
    }));
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let wanted = text.get_untracked().trim().to_owned();
        if wanted.is_empty() {
            return;
        }
        problem.set(None);
        text.set(String::new());
        // Other words are another line, or they would go with the one that the server can have.
        let is_other = tried.get_value() && before.with_value(|before| *before != wanted);
        let id = if is_other {
            new_id().to_string()
        } else {
            next.get_untracked()
        };
        tried.set_value(false);
        next.set(new_id().to_string());
        lines.update(|lines| {
            lines.push(Line {
                id: id.clone(),
                text: wanted.clone(),
                why: None,
            });
        });
        add(id, wanted);
    };
    let row = move |one: Line| {
        let (id, again) = (one.id.clone(), one.clone());
        view! {
            <li class="tile coming">
                <span>{one.text}</span>
                <span class="problem" role="alert">
                    {one.why}
                </span>
                <div class="actions">
                    <button
                        class="link"
                        type="button"
                        on:click=move |_| {
                            lines
                                .update(|lines| {
                                    if let Some(own) = lines.iter_mut().find(|own| own.id == again.id) {
                                        own.why = None;
                                    }
                                });
                            add(again.id.clone(), again.text.clone());
                        }
                    >
                        "Try again"
                    </button>
                    <button class="link" type="button" on:click=move |_| drop(&id)>
                        "Discard"
                    </button>
                </div>
            </li>
        }
    };
    view! {
        <form class="inline" on:submit=submit>
            <TextField label="Add to the checklist" value=text required=false />
            <button class="button" type="submit">
                "Add"
            </button>
        </form>
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
        <Show when=move || !left().is_empty()>
            <ul role="list" class="stack" aria-label="Lines that weren't added">
                <For each=left key=|one| (one.id.clone(), one.why.clone()) children=row />
            </ul>
        </Show>
    }
}

/// Everything about one line but its tick. Loaded with the first use: see
/// `tools.rs`.
#[component]
pub fn ItemDialog(
    whole: Whole,
    items: Memo<Vec<ChecklistItem>>,
    changing: RwSignal<Option<String>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    Effect::new(move |_| {
        if !open.get() {
            changing.set(None);
        }
    });
    let place = move || {
        let id = changing.get()?;
        items.with(|items| items.iter().position(|item| item.id == id))
    };
    let now = Signal::derive(move || {
        let id = changing.get()?;
        items.with(|items| {
            let item = items.iter().find(|item| item.id == id)?;
            Some(item.text.clone())
        })
    });
    let held = Signal::derive(move || {
        let id = changing.get()?;
        whole.held(|card| {
            let item = card.checklist.iter().find(|item| item.id == id)?;
            Some(item.text.clone())
        })
    });
    // Each time that this opens, it is about another line.
    let slot = move || {
        let id = changing.get_untracked().unwrap_or_default();
        (item_slot(&id), "Checklist line of")
    };
    // What the line said when this was opened, or what this person has made of it here.
    let seen = StoredValue::new(String::new());
    let problem = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        if changing.with(Option::is_some) {
            seen.set_value(now.get_untracked().unwrap_or_default());
            problem.set(None);
        }
    });
    let write = Callback::new(move |text: Writing| {
        seen.set_value(text.text.clone());
        let id = changing.get_untracked().unwrap_or_default();
        Change::Item(ItemChange::Write { id, text })
    });
    // In front of the line above, or of the one after the next.
    let step = move |up: bool| {
        let (Some(at), Some(id)) = (place(), changing.get()) else {
            return None;
        };
        items.with(|items| {
            if up {
                let before = Some(items.get(at.checked_sub(1)?)?.id.clone());
                return Some(ItemChange::Move { id, before });
            }
            items.get(at + 1)?;
            let before = items.get(at + 2).map(|item| item.id.clone());
            Some(ItemChange::Move { id, before })
        })
    };
    let mover = move |text: &'static str, up: bool| {
        view! {
            <button
                class="button"
                type="button"
                aria-disabled=move || step(up).is_none().to_string()
                on:click=move |_| {
                    if let Some(change) = untrack(move || step(up)) {
                        whole.apply(Change::Item(change));
                    }
                }
            >
                {text}
            </button>
        }
    };
    let remove = move |_| {
        let Some(id) = changing.get_untracked() else {
            return open.set(false);
        };
        let text = seen.get_value();
        let there = now.get_untracked();
        if let Some(there) = there.filter(|there| there.trim() != text.trim()) {
            // The field still has the old words, so nobody has seen these.
            problem.set(Some(format!(
                "The line says “{there}” now. Remove it again if you mean that."
            )));
            return seen.set_value(there);
        }
        whole.apply(Change::Item(ItemChange::Remove { id, text }));
        open.set(false);
    };
    view! {
        <Dialog open title="Checklist item">
            <LineForm
                whole
                label="Text"
                at=slot()
                now
                held
                change=write
                close=Callback::new(move |()| open.set(false))
            />
            <Show when=move || problem.with(Option::is_some)>
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
            </Show>
            <div class="actions">
                {mover("Up", true)} {mover("Down", false)}
                <button class="button danger" type="button" on:click=remove>
                    "Remove"
                </button>
            </div>
        </Dialog>
    }
}
