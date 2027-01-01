//! What this account wants others to see of its presence.
use crate::{act, run};
use aulora_api::{
    Failure,
    people::{Choice as Wanted, GetStatus, SetStatus, SetStatusText},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, Latest, Show, Text, TextField};
use leptos::{prelude::*, task::spawn_local};

const CHOICES: [(&str, &str, Wanted); 4] = [
    ("automatic", "Follow my devices", Wanted::Automatic),
    ("idle", "Away", Wanted::Idle),
    ("dnd", "Do not disturb", Wanted::Dnd),
    ("invisible", "Appear offline", Wanted::Invisible),
];

/// In the settings, and in the dialog beside the list of channels.
#[component]
pub fn StatusForm(shell: Shell) -> impl IntoView {
    let (says, status) = (Text::new(""), Text::new("automatic"));
    shell.protect(Signal::derive(move || says.is_changed()));
    // Nobody knows what it is now.
    let lost = RwSignal::new(false);
    let reads = Latest::default();
    let look = move || async move {
        let read = reads.begin();
        let asked = (status.ask(), says.ask());
        let found = shell.http().ask(&GetStatus {}).await;
        if reads.is_last(read) {
            lost.try_set(found.is_err());
        }
        let found = found?;
        let own = CHOICES.iter().find(|(.., choice)| *choice == found.choice);
        let own = own.map_or("automatic", |own| own.0);
        status.answer(asked.0, own.to_owned());
        let text = found.presence.text.map(|text| text.text);
        says.answer(asked.1, text.unwrap_or_default());
        Ok::<(), Failure>(())
    };
    let load = move || {
        spawn_local(async move {
            let _ = look().await;
        });
    };
    load();
    // From the other form, or from another device. What is typed here stays.
    shell.heeds("status", move |_| load());
    let tell = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let taken = says.take();
        spawn_local(async move {
            if taken.is_untouched() {
                // The field is empty only because the answer isn't here yet.
                match look().await {
                    Ok(()) => shell.say("Saved"),
                    Err(failure) => shell.tell(failure.message),
                }
                return;
            }
            if says.ready_as(&taken).is_none() {
                return shell.tell("Choose first which status text to keep.");
            }
            let text = taken.text.trim().to_owned();
            let command = SetStatusText {
                text: (!text.is_empty()).then_some(text),
                until: None,
            };
            if act(shell, &command).await.is_some() {
                says.saved(taken.text);
                shell.say("Saved");
            }
        });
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
            // The first answer can come after this one, and say what was chosen before.
            status.value.try_set(id.clone());
            status.saved(id);
        });
    });
    view! {
        <Show when=move || lost.get()>
            <p class="problem" role="alert">
                "Your status couldn't be loaded."
            </p>
            <button class="button" type="button" on:click=move |_| load()>
                "Load the status again"
            </button>
        </Show>
        <Choice label="Status" options value=status.value on_change=choose />
        <form class="inline" on:submit=tell>
            <TextField label="Status text" value=says.value required=false />
            <button class="button" type="submit">
                "Save the status"
            </button>
        </form>
        {says.meanwhile()}
    }
}
