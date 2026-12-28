//! What others see of this account, and its address.
use crate::{NOTHING, account, run};
use aulora_api::{
    identity::{Mailed, SignIn, Verify, path},
    people::{Choice as Wanted, GetProfile, GetStatus, SetBio, SetName, SetStatus, SetStatusText},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, Show, TextArea, TextField};
use leptos::{prelude::*, task::spawn_local};

const CHOICES: [(&str, &str, Wanted); 4] = [
    ("automatic", "Follow my devices", Wanted::Automatic),
    ("idle", "Away", Wanted::Idle),
    ("dnd", "Do not disturb", Wanted::Dnd),
    ("invisible", "Appear offline", Wanted::Invisible),
];

#[component]
pub(crate) fn ProfileForm(shell: Shell) -> impl IntoView {
    let field = || RwSignal::new(String::new());
    let (name, bio, says) = (field(), field(), field());
    let status = RwSignal::new("automatic".to_owned());
    let filled = StoredValue::new(false);
    Effect::new(move |_| {
        let me = account().me().get().filter(|_| !filled.get_value());
        let Some(me) = me else { return };
        filled.set_value(true);
        name.set(me.name);
        let user = me.user;
        spawn_local(async move {
            let http = shell.http();
            // Someone who isn't a member yet has neither.
            if let Ok(found) = http.ask(&GetProfile { user }).await {
                bio.try_set(found.bio.unwrap_or_default());
            }
            if let Ok(found) = http.ask(&GetStatus {}).await {
                let own = CHOICES.iter().find(|(.., choice)| *choice == found.choice);
                status.try_set(own.map_or("automatic", |own| own.0).to_owned());
                let text = found.presence.text.map(|text| text.text);
                says.try_set(text.unwrap_or_default());
            }
        });
    });
    let saved = move || shell.say("Saved");
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let name = name.get_untracked();
        run(shell, SetName { name }, move |()| {
            account().refresh();
            saved();
        });
    };
    let describe = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let bio = bio.get_untracked();
        run(shell, SetBio { bio }, move |()| saved());
    };
    let tell = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let text = says.get_untracked().trim().to_owned();
        let command = SetStatusText {
            text: (!text.is_empty()).then_some(text),
            until: None,
        };
        run(shell, command, move |()| saved());
    };
    let options = Signal::derive(|| {
        CHOICES
            .map(|(id, text, _)| (id.to_owned(), text.to_owned()))
            .to_vec()
    });
    let choose = Callback::new(move |id: String| {
        let Some((.., choice)) = CHOICES.iter().find(|(own, ..)| *own == id) else {
            return;
        };
        let choice = *choice;
        run(shell, SetStatus { choice }, move |()| {
            status.try_set(id);
        });
    });
    view! {
        <section aria-labelledby="profile-title">
            <h2 id="profile-title">"What others see"</h2>
            <form class="inline" on:submit=rename>
                <TextField label="Name" autocomplete="name" value=name />
                <button class="button" type="submit">
                    "Save the name"
                </button>
            </form>
            <form on:submit=describe>
                <TextArea label="About you" value=bio />
                <button class="button" type="submit">
                    "Save the text"
                </button>
            </form>
            <Choice label="Status" options value=status on_change=choose />
            <form class="inline" on:submit=tell>
                <TextField label="Status text" value=says required=false />
                <button class="button" type="submit">
                    "Save the status"
                </button>
            </form>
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
