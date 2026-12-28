//! What others see of this account, and its address.
use crate::{NOTHING, account, run, status::StatusForm};
use aulora_api::{
    identity::{Mailed, SignIn, Verify, path},
    people::{GetProfile, SetBio, SetName},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Show, Text, TextArea, TextField};
use leptos::{prelude::*, task::spawn_local};

#[component]
pub(crate) fn ProfileForm(shell: Shell) -> impl IntoView {
    let (name, bio) = (Text::new(""), Text::new(""));
    let asked = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(me) = account().me().get() else {
            return;
        };
        name.follow(me.name);
        if asked.get_value() {
            return;
        }
        asked.set_value(true);
        let user = me.user;
        spawn_local(async move {
            let http = shell.http();
            // Someone who isn't a member yet has none.
            if let Ok(found) = http.ask(&GetProfile { user }).await {
                bio.follow(found.bio.unwrap_or_default());
            }
        });
    });
    let saved = move || shell.say("Saved");
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let typed = name.value.get_untracked();
        let command = SetName {
            name: typed.clone(),
        };
        run(shell, command, move |()| {
            name.saved(typed);
            account().refresh();
            saved();
        });
    };
    let describe = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let bio = bio.value.get_untracked();
        run(shell, SetBio { bio }, move |()| saved());
    };
    view! {
        <section aria-labelledby="profile-title">
            <h2 id="profile-title">"What others see"</h2>
            <form class="inline" on:submit=rename>
                <TextField label="Name" autocomplete="name" value=name.value />
                <button class="button" type="submit">
                    "Save the name"
                </button>
            </form>
            {name.meanwhile()}
            <form on:submit=describe>
                <TextArea label="About you" value=bio.value />
                <button class="button" type="submit">
                    "Save the text"
                </button>
            </form>
            <StatusForm shell />
        </section>
    }
}

/// The address of the account. The first owner may still have to prove it.
#[component]
pub(crate) fn Address(shell: Shell) -> impl IntoView {
    let me = account().me();
    let proof = StoredValue::new(None::<String>);
    let asked = RwSignal::new(false);
    let code = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let ask = move |_| {
        spawn_local(async move {
            let http = shell.http();
            match http.call::<Mailed>(path::VERIFY_OWN, &NOTHING).await {
                Ok(mailed) => {
                    proof.try_set_value(Some(mailed.proof));
                    problem.try_set(None);
                    asked.try_set(true);
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(proof) = proof.get_value() else {
            return;
        };
        let verify = Verify {
            proof,
            code: code.get_untracked().split_whitespace().collect(),
            device: crate::sign_in::device(),
        };
        spawn_local(async move {
            match shell.http().call::<SignIn>(path::VERIFY, &verify).await {
                Ok(_) => {
                    asked.try_set(false);
                    problem.try_set(None);
                    account().refresh();
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let proven = Memo::new(move |_| me.with(|me| me.as_ref().is_none_or(|me| me.email_verified)));
    view! {
        <section aria-labelledby="address-title">
            <h2 id="address-title">"Address"</h2>
            <p>{move || me.with(|me| me.as_ref().map(|me| me.email.clone()))}</p>
            <Show when=move || !proven.get()>
                <Show
                    when=move || asked.get()
                    fallback=move || {
                        view! {
                            <button class="button" type="button" on:click=ask>
                                "Confirm this address"
                            </button>
                        }
                    }
                >
                    <form class="inline" on:submit=submit>
                        <TextField
                            label="Code from the mail"
                            autocomplete="one-time-code"
                            value=code
                        />
                        <button class="button primary" type="submit">
                            "Confirm"
                        </button>
                    </form>
                </Show>
            </Show>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
        </section>
    }
}
