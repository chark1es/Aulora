use aulora_web_client::Http;
use aulora_web_shell::Shell;
use aulora_web_ui::Field;
use leptos::{html::Input, prelude::*, task::spawn_local};

/// Asks the fake server for a session. Any name will do, except `nobody`.
pub fn sign_in(shell: Shell) -> AnyView {
    let name = NodeRef::<Input>::new();
    let problem = RwSignal::new(None::<String>);
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(field) = name.get_untracked() else {
            return;
        };
        if matches!(field.value().trim(), "" | "nobody") {
            problem.set(Some("That name can't sign in.".into()));
            let _ = field.focus();
            return;
        }
        spawn_local(async move {
            let reply = Http::session().post("/test/sign-in", "{}").await;
            if reply.is_some_and(|r| r.status == 200) {
                shell.signed_in();
            } else {
                problem.set(Some("The server can't be reached.".into()));
            }
        });
    };
    view! {
        <main class="sign-in">
            <form on:submit=submit novalidate=true aria-labelledby="sign-in-title">
                <h1 id="sign-in-title">"Sign in to Aulora"</h1>
                <Field id="name" label="Name" autocomplete="username" problem node=name />
                <button class="button primary" type="submit">"Sign in"</button>
            </form>
        </main>
    }
    .into_any()
}
