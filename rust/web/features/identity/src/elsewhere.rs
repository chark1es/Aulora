//! The list of other servers, to add to, rename and shorten.
use aulora_web_shell::{Server, Shell, host};
use aulora_web_ui::{Dialog, For, Show, TextField};
use leptos::prelude::*;

#[component]
pub(crate) fn OtherServers(shell: Shell) -> impl IntoView {
    let servers = shell.servers();
    let others = servers.others();
    let (name, address) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let problem = RwSignal::new(None::<String>);
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let added = servers.add(&name.get_untracked(), &address.get_untracked());
        if added.is_ok() {
            name.set(String::new());
            address.set(String::new());
            shell.say("Added");
        }
        problem.set(added.err());
    };
    let chosen = RwSignal::new(None::<Server>);
    let (open, renamed) = (RwSignal::new(false), RwSignal::new(String::new()));
    let finish = move |done: Result<(), String>| {
        problem.set(done.err());
        open.set(false);
    };
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if let Some(server) = chosen.get_untracked() {
            finish(servers.rename(&server.address, &renamed.get_untracked()));
        }
    };
    let remove = move |_| {
        if let Some(server) = chosen.get_untracked() {
            finish(servers.remove(&server.address));
        }
    };
    let row = move |server: Server| {
        let own = StoredValue::new(server.clone());
        view! {
            <li class="row">
                <span>
                    <a href=server.address.clone() rel="noreferrer">
                        {server.name.clone()}
                    </a>
                    " "
                    <span class="hint">{host(&server.address).to_owned()}</span>
                </span>
                <button
                    class="link"
                    type="button"
                    aria-haspopup="dialog"
                    aria-label=format!("Change {}", server.name)
                    on:click=move |_| {
                        let server = own.get_value();
                        renamed.set(server.name.clone());
                        chosen.set(Some(server));
                        open.set(true);
                    }
                >
                    "Change"
                </button>
            </li>
        }
    };
    view! {
        <section class="stack" aria-label="Other servers">
            <h2>"Other servers"</h2>
            <p class="hint">
                "Links to other Aulora servers that you use. They stand on the left and are kept in this browser. You sign in to each by itself."
            </p>
            <Show when=move || others.with(|others| !others.is_empty())>
                <ul role="list" class="rows" aria-label="Other servers">
                    <For
                        each=move || others.get()
                        key=|one| (one.address.clone(), one.name.clone())
                        children=row
                    />
                </ul>
            </Show>
            <form on:submit=add>
                <TextField label="Address of the server" value=address />
                <TextField label="What you call it" value=name required=false />
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
                <button class="button" type="submit">
                    "Add server"
                </button>
            </form>
            <Dialog open title="Change this server">
                <form on:submit=rename>
                    <TextField label="What you call it" value=renamed />
                    <div class="actions">
                        <button class="button primary" type="submit">
                            "Save"
                        </button>
                        <button class="button danger" type="button" on:click=remove>
                            "Remove from the list"
                        </button>
                    </div>
                </form>
            </Dialog>
        </section>
    }
}
