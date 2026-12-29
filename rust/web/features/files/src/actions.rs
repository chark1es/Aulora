//! What someone does with a whole file, wherever it is shown.
use crate::{
    may, name,
    passing::{Pass, Passing, Question},
};
use aulora_api::{
    Command, Id,
    access::Permission,
    files::{Delete, File, FilePlace, Person, Rename, Undelete},
};
use aulora_client_files::rights::{Allowed, Rights};
use aulora_web_identity::run;
use aulora_web_shell::{Part, Shell, on_first_use};
use aulora_web_ui::{Choice, Confirm, Dialog, For, Show, TextField, Toggle};
use aulora_web_workspace::{choose_people, workspace};
use leptos::prelude::*;
use std::collections::BTreeSet;

/// Everybody but its owner who may use a file by name.
pub fn others(file: &File) -> Vec<Person> {
    let mut people = file.people.clone();
    people.retain(|person| person.user != file.owner);
    people
}

/// What the dialog is about. The part finds it in the context.
#[derive(Clone, Copy)]
struct About {
    file: Signal<Option<File>>,
    open: RwSignal<bool>,
    /// Hears of every change.
    done: Callback<()>,
}

/// Name, place, people and deletion of one file, in a part that comes when somebody opens
/// it. `done` hears of every change.
pub fn file_dialog(
    shell: Shell,
    part: Part,
    file: Signal<Option<File>>,
    open: RwSignal<bool>,
    done: Callback<()>,
) -> AnyView {
    let needs = move || provide_context(About { file, open, done });
    on_first_use(shell, part, vec![open], Box::new(needs))
}

/// Draws the dialog that is in the context.
pub fn dialog(shell: Shell) -> AnyView {
    let Some(About { file, open, done }) = use_context() else {
        return ().into_any();
    };
    Effect::new(move |_| {
        // Someone else can have taken it away.
        if open.get() && file.with(Option::is_none) {
            open.set(false);
        }
    });
    let title = move || file.with(|file| file.as_ref().map(name).unwrap_or_default());
    let allows = move |ask: fn(Rights<'_>) -> Allowed| {
        file.with(|file| file.as_ref().is_some_and(|file| may(shell, file, ask)))
    };
    let renames = Memo::new(move |_| allows(|rights| rights.rename()));
    let shares = Memo::new(move |_| allows(|rights| rights.share()));
    let deletes = Memo::new(move |_| allows(|rights| rights.delete()));
    let returns = Memo::new(move |_| allows(|rights| rights.undelete()));
    let id = move || file.with_untracked(|file| file.as_ref().map(|file| file.id.clone()));

    let naming = RwSignal::new(String::new());
    Effect::new(move |_| {
        if open.get() {
            let now = file.with_untracked(|file| file.as_ref()?.name.clone());
            naming.set(now.unwrap_or_default());
        }
    });
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if let Some(file) = id() {
            let name = naming.get_untracked().trim().to_owned();
            send(shell, Rename { file, name }, open, done);
        }
    };

    let place = Signal::derive(move || {
        file.with(|file| match file.as_ref().map(|file| &file.place) {
            Some(FilePlace::Channel(id)) => id.to_string(),
            _ => String::new(),
        })
    });
    let places = Signal::derive(move || {
        let now = place.get();
        let private = allows(|rights| rights.move_to(&FilePlace::Private));
        let mut all = vec![];
        if private || now.is_empty() {
            all.push((String::new(), "In no channel".to_owned()));
        }
        let channels = workspace().channels().get();
        let mut named: Vec<(String, String)> = channels
            .values()
            .filter(|channel| {
                // The server's own rule. Nobody has to have joined it.
                let takes = channel.permissions.has(Permission::ViewChannel)
                    && !channel.archived
                    && !channel.kind.is_direct()
                    && channel.permissions.has(Permission::AttachFiles);
                takes || channel.id.to_string() == now
            })
            .map(|channel| (channel.id.to_string(), workspace().title(channel)))
            .collect();
        named.sort_by(|a, b| a.1.cmp(&b.1));
        all.extend(named);
        all
    });
    let passing = Passing::new(shell, file, done);
    let go = Callback::new(move |to: String| {
        let place = Id::new(to).map_or(FilePlace::Private, FilePlace::Channel);
        passing.start(Pass::Move(place));
    });

    let people =
        Memo::new(move |_| file.with(|file| file.as_ref().map(others).unwrap_or_default()));
    // Each change is made of the list as it is on screen, and goes with it.
    let share = move |all: Vec<Person>| {
        let seen = people.get_untracked();
        passing.start(Pass::Share { seen, people: all });
    };
    let adding = RwSignal::new(false);
    let chosen = RwSignal::new(BTreeSet::<Id>::new());
    Effect::new(move |_| {
        if !open.get() {
            // Whoever goes away hasn't said yes.
            passing.drop_it();
            adding.set(false);
            chosen.set(BTreeSet::new());
        }
    });
    let add = move |_| {
        let mut all = people.get_untracked();
        for user in chosen.get_untracked() {
            if all.iter().all(|person| person.user != user) {
                all.push(Person { user, edit: false });
            }
        }
        share(all);
        adding.set(false);
        chosen.set(BTreeSet::new());
    };
    let person = move |one: Person| {
        let (user, gone, named) = (one.user.clone(), one.user.clone(), one.user);
        let removed = named.clone();
        let change = Callback::new(move |edit: bool| {
            let mut all = people.get_untracked();
            for person in all.iter_mut().filter(|person| person.user == user) {
                person.edit = edit;
            }
            share(all);
        });
        let remove = move |_| {
            let mut all = people.get_untracked();
            all.retain(|person| person.user != gone);
            share(all);
        };
        view! {
            <li class="row">
                <Toggle
                    label=Signal::derive(move || {
                        format!("{} can change it", workspace().name(&named))
                    })
                    checked=one.edit
                    on_change=change
                />
                <button
                    class="link"
                    type="button"
                    aria-label=move || format!("Stop sharing with {}", workspace().name(&removed))
                    on:click=remove
                >
                    "Remove"
                </button>
            </li>
        }
    };

    let sure = RwSignal::new(false);
    let delete = Callback::new(move |()| {
        if let Some(file) = id() {
            send(shell, Delete { file }, open, done);
        }
    });
    let bring_back = move |_| {
        if let Some(file) = id() {
            send(shell, Undelete { file }, open, done);
        }
    };
    view! {
        <Dialog open title=Signal::derive(title)>
            <Show when=move || renames.get()>
                <form on:submit=rename>
                    <TextField label="Name" value=naming />
                    <button class="button" type="submit">
                        "Rename"
                    </button>
                </form>
                <Choice label="Channel" options=places value=place on_change=go />
            </Show>
            <Show when=move || shares.get()>
                <h3>"Shared with"</h3>
                <Show when=move || people.with(Vec::is_empty)>
                    <p class="hint">"Nobody by name."</p>
                </Show>
                <ul role="list" class="rows" aria-label="Shared with">
                    <For
                        each=move || people.get()
                        key=|one| (one.user.clone(), one.edit)
                        children=person
                    />
                </ul>
                <Show
                    when=move || adding.get()
                    fallback=move || {
                        view! {
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| adding.set(true)
                            >
                                "Share with people"
                            </button>
                        }
                    }
                >
                    {choose_people(chosen, false)}
                    <button
                        class="button primary"
                        type="button"
                        aria-disabled=move || chosen.with(BTreeSet::is_empty).to_string()
                        on:click=add
                    >
                        "Share"
                    </button>
                </Show>
            </Show>
            <Show when=move || passing.waits()>
                <p class="hint" role="status">
                    "Looking at what the file says…"
                </p>
            </Show>
            <div class="actions">
                <Show when=move || deletes.get()>
                    <button class="button" type="button" on:click=move |_| sure.set(true)>
                        "Delete"
                    </button>
                </Show>
                <Show when=move || returns.get()>
                    <button class="button primary" type="button" on:click=bring_back>
                        "Bring it back"
                    </button>
                </Show>
            </div>
        </Dialog>
        <Question passing />
        <Confirm
            open=sure
            title="Delete this file?"
            text="Nobody sees it any more. It can be brought back for 30 days."
            action="Delete"
            on_yes=delete
        />
    }
    .into_any()
}

/// Runs a command that ends what the dialog was open for.
fn send<C: Command<Output = ()>>(
    shell: Shell,
    command: C,
    open: RwSignal<bool>,
    done: Callback<()>,
) {
    run(shell, command, move |()| {
        open.try_set(false);
        done.try_run(());
    });
}
