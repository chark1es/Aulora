//! What others see of this account, and its address.
use crate::{NOTHING, account, act, run, status::StatusForm};
use aulora_api::{
    Failure, Id,
    identity::{Mailed, SignIn, Verify, path},
    people::{GetProfile, SetBio, SetName},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Saves, Show, Taken, Text, TextArea, TextField};
use leptos::{prelude::*, task::spawn_local};

/// Someone who isn't a member yet has no text. An error is why nobody knows what it is now.
async fn look(shell: Shell, user: Id, bio: Text) -> Result<(), Failure> {
    let asked = bio.ask();
    let found = shell.http().ask(&GetProfile { user }).await?;
    bio.answer(asked, found.bio.unwrap_or_default());
    Ok(())
}

#[component]
pub(crate) fn ProfileForm(shell: Shell) -> impl IntoView {
    let (name, bio) = (Text::new(""), Text::long());
    // One that waits is only in here, also if the field has the old text again by then.
    let saves = Saves::<(Id, Taken)>::default();
    shell.protect(Signal::derive(move || {
        name.is_changed() || bio.is_changed() || saves.is_busy()
    }));
    let asked = StoredValue::new(false);
    // Nobody knows what the text is now.
    let lost = RwSignal::new(false);
    let load = move || {
        let Some(user) = shell.user().get_untracked() else {
            return;
        };
        spawn_local(async move {
            let found = look(shell, user, bio).await;
            lost.try_set(found.is_err());
        });
    };
    Effect::new(move |_| {
        let Some(me) = account().me().get() else {
            return;
        };
        name.follow(me.name);
        if asked.get_value() {
            return;
        }
        asked.set_value(true);
        load();
    });
    let saved = move || shell.say("Saved");
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(typed) = name.ready() else {
            return shell.tell("Choose first which name to keep.");
        };
        let command = SetName {
            name: typed.clone(),
        };
        run(shell, command, move |()| {
            name.saved(typed);
            account().refresh();
            saved();
        });
    };
    let save = move |(user, taken): (Id, Taken)| async move {
        // Nothing says that another device has changed it, so this asks before.
        let found = look(shell, user, bio).await;
        if bio.value.is_disposed() {
            return false;
        }
        // Without that answer, it could replace a text that they haven't seen.
        if let Err(failure) = found {
            shell.tell(failure.message);
            return true;
        }
        lost.set(false);
        if taken.is_untouched() {
            // The field has only now what is saved.
            saved();
        } else if let Some(typed) = bio.ready_as(&taken) {
            let command = SetBio { bio: typed.clone() };
            if act(shell, &command).await.is_some() {
                bio.saved(typed);
                saved();
            }
        }
        // Otherwise both texts stand there now.
        true
    };
    let describe = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if let Some(user) = shell.user().get_untracked() {
            saves.run((user, bio.take()), save);
        }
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
                <Show when=move || lost.get()>
                    <p class="problem" role="alert">
                        "Your saved text couldn't be loaded."
                    </p>
                    <button class="button" type="button" on:click=move |_| load()>
                        "Load it again"
                    </button>
                </Show>
                {bio.meanwhile()}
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
