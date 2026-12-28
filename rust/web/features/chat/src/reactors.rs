//! Everyone who reacted to a message. Its button names only the first few. Only for the part:
//! see `dialogs.rs`.
use crate::row::Author;
use aulora_api::{
    Id,
    access::Cursor,
    chat::{Message, Reactors},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Dialog, For, Show};
use leptos::{prelude::*, task::spawn_local};

#[component]
pub fn ReactorList(
    shell: Shell,
    open: RwSignal<bool>,
    message: RwSignal<Option<Message>>,
) -> impl IntoView {
    let each = move || {
        let message = message.get_untracked();
        let all = message.into_iter().flat_map(|message| {
            let id = message.id;
            let reactions = message.reactions.into_iter();
            reactions.map(move |own| (id.clone(), own.emoji, own.count))
        });
        all.map(|(id, emoji, count)| view! { <One shell id emoji count /> })
            .collect_view()
    };
    view! {
        <Dialog open title="Who reacted">
            {each}
        </Dialog>
    }
}

#[component]
fn One(shell: Shell, id: Id, emoji: String, count: u32) -> impl IntoView {
    let people = RwSignal::new(Vec::<Id>::new());
    let next = RwSignal::new(None::<Cursor>);
    let problem = RwSignal::new(None::<String>);
    let title = format!("{emoji} {count}");
    let about = StoredValue::new((id, emoji));
    let load = move |after: Option<Cursor>| {
        let (message, emoji) = about.get_value();
        spawn_local(async move {
            let question = Reactors {
                message,
                emoji,
                after,
            };
            let page = shell.http().ask(&question).await;
            if people.is_disposed() {
                return;
            }
            match page {
                Ok(page) => {
                    people.update(|people| people.extend(page.items));
                    next.set(page.next);
                    problem.set(None);
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    load(None);
    let label = title.clone();
    view! {
        <section class="stack">
            <h3>{title}</h3>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <ul role="list" class="links" aria-label=label>
                <For each=move || people.get() key=Clone::clone let(user)>
                    <li>
                        <Author user />
                    </li>
                </For>
            </ul>
            <Show when=move || next.with(Option::is_some)>
                <button class="button" type="button" on:click=move |_| load(next.get_untracked())>
                    "Show more"
                </button>
            </Show>
        </section>
    }
}
