//! One conversation from the fake server's stream: snapshot, events, older
//! pages, a composer and its draft.
use aulora_api::{Command, Query};
use aulora_storage::DraftSave;
use aulora_web_client::StreamUpdate;
use aulora_web_shell::{Feature, Place, Route, Shell, Storage, View};
use aulora_web_ui::{Composer, Menu, MenuItem, Rows, Timeline};
use leptos::{ev::MouseEvent, prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const STREAM: &str = "demo:room";

#[derive(Clone, Serialize, Deserialize)]
struct Message {
    seq: i64,
    author: String,
    body: String,
}

#[derive(Serialize, Deserialize)]
struct Messages {
    messages: Vec<Message>,
}

#[derive(Serialize, Deserialize)]
struct Say {
    body: String,
}
impl Command for Say {
    const NAME: &'static str = "demo.send";
    type Output = i64;
}

#[derive(Serialize, Deserialize)]
struct Page {
    before: i64,
}
impl Query for Page {
    const NAME: &'static str = "demo.page";
    type Output = Messages;
}

#[derive(Default)]
struct Held {
    /// The number of the first message's row.
    first: i64,
    messages: VecDeque<Message>,
    loading: bool,
}

pub struct Room;

impl Feature for Room {
    fn name(&self) -> &'static str {
        "chat"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Chat")
    }
    fn home(&self) -> Route {
        Route::Chat
    }
}

impl View for Room {
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        room(shell, place).into_any()
    }
}

fn room(shell: Shell, place: Place) -> impl IntoView {
    let held = StoredValue::new(Held::default());
    let rows = Rows::new(0, 70.);
    let subscription = StoredValue::new_local(None);
    subscription.set_value(Some(shell.live().subscribe(
        STREAM,
        move |update| match update {
            StreamUpdate::Snapshot { data, .. } => {
                let Ok(page) = serde_json::from_value::<Messages>(data.clone()) else {
                    return;
                };
                let first = rows.reset(page.messages.len());
                held.set_value(Held {
                    first,
                    messages: page.messages.into(),
                    loading: false,
                });
                rows.follow();
            }
            StreamUpdate::Event {
                data: Some(data), ..
            } => {
                let Ok(message) = serde_json::from_value::<Message>(data.clone()) else {
                    return;
                };
                if place.visible.get_untracked() {
                    shell.say(format!("{}: {}", message.author, message.body));
                }
                held.update_value(|h| h.messages.push_back(message));
                rows.append(1);
            }
            StreamUpdate::Closed(_) => shell.tell("This conversation is gone."),
            _ => {}
        },
    )));
    on_cleanup(move || {
        subscription.try_set_value(None);
    });

    let near = rows.near_start();
    Effect::new(move |_| {
        if near.get() {
            older(shell, held, rows);
        }
    });

    let row = move |number: i64| {
        let message = held.with_value(|h| {
            let index = usize::try_from(number - h.first).ok()?;
            h.messages.get(index).cloned()
        });
        message
            .map(|m| {
                view! {
                    <span class="by">{m.author}</span>
                    <p dir="auto">{m.body}</p>
                }
            })
            .into_any()
    };
    let menu = Menu::default();
    let asked = move |event: MouseEvent| {
        if let Some((_, row)) = rows.asked(&event) {
            let items = ["Answer", "Forward", "Archive", "Forget"];
            let items = items.map(|name| {
                MenuItem::new(name, move || shell.say(format!("Chosen: {name}")))
                    .danger(name == "Forget")
            });
            menu.open(&event, &row, "Actions", items.into());
        }
    };
    view! {
        <div class="conversation" on:contextmenu=asked>
            <header>
                <h1>"#field-guide"</h1>
            </header>
            <Timeline rows label="Messages" row />
            {menu.draw()}
            {composer(shell, rows)}
        </div>
    }
}

/// Loads the page before the first message, once at a time.
fn older(shell: Shell, held: StoredValue<Held>, rows: Rows) {
    let before = held.with_value(|h| {
        let first = h.messages.front().map_or(0, |m| m.seq);
        (!h.loading && first > 1).then_some(first)
    });
    let Some(before) = before else { return };
    held.update_value(|h| h.loading = true);
    spawn_local(async move {
        let page = shell.http().ask(&Page { before }).await;
        let Some(first) = held.try_with_value(|h| h.messages.front().map(|m| m.seq)) else {
            return;
        };
        let mut count = 0;
        held.update_value(|h| {
            h.loading = false;
            // A snapshot can have replaced everything meanwhile.
            if let (Ok(page), true) = (page, first == Some(before)) {
                count = page.messages.len();
                h.first -= count as i64;
                for message in page.messages.into_iter().rev() {
                    h.messages.push_front(message);
                }
            }
        });
        if count > 0 {
            rows.prepend(count);
            // Still at the start, if the page was short.
            if rows.near_start().get_untracked() {
                older(shell, held, rows);
            }
        }
    });
}

fn composer(shell: Shell, rows: Rows) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let revision = StoredValue::new(None::<u64>);
    let storage = shell.storage();
    Effect::new(move |_| {
        if !matches!(storage.get(), Storage::Ready | Storage::MemoryOnly) {
            revision.set_value(None);
            return;
        }
        let saved = shell
            .local()
            .and_then(|local| local.with(|s| s.draft(STREAM, "")).ok());
        if let Some(saved) = saved {
            revision.set_value(Some(saved.revision));
            // What was typed while it loaded is newer.
            if draft.with_untracked(String::is_empty) {
                draft.set(saved.text);
            }
        }
    });
    Effect::new(move |_| {
        let text = draft.get();
        // Again once the store can be written to, for what came before.
        storage.track();
        if let (Some(local), Some(base)) = (shell.local(), revision.get_value()) {
            match local.with(|s| s.save_draft(STREAM, "", base, &text)) {
                Ok(DraftSave::Saved(next)) => revision.set_value(Some(next)),
                Ok(DraftSave::Conflict(other)) => revision.set_value(Some(other.revision)),
                Err(_) => {}
            }
        }
    });
    let send = Callback::new(move |()| {
        let body = draft.get_untracked().trim().to_owned();
        if body.is_empty() {
            return;
        }
        draft.set(String::new());
        rows.follow();
        spawn_local(async move {
            if let Err(failure) = shell.live().run(&Say { body: body.clone() }).await {
                shell.say(failure.message);
                // Hand the words back, unless something new was written.
                if draft.try_with_untracked(String::is_empty) == Some(true) {
                    draft.set(body);
                }
            }
        });
    });
    view! { <Composer label="Message #field-guide" draft on_send=send /> }
}
