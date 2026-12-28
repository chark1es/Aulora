//! What this account wants others to see of its presence.
use crate::run;
use aulora_api::people::{Choice as Wanted, GetStatus, SetStatus, SetStatusText};
use aulora_web_shell::Shell;
use aulora_web_ui::{Choice, TextField};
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
    let says = RwSignal::new(String::new());
    let status = RwSignal::new("automatic".to_owned());
    spawn_local(async move {
        // Someone who isn't a member yet has none.
        if let Ok(found) = shell.http().ask(&GetStatus {}).await {
            let own = CHOICES.iter().find(|(.., choice)| *choice == found.choice);
            status.try_set(own.map_or("automatic", |own| own.0).to_owned());
            let text = found.presence.text.map(|text| text.text);
            says.try_set(text.unwrap_or_default());
        }
    });
    let tell = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let text = says.get_untracked().trim().to_owned();
        let command = SetStatusText {
            text: (!text.is_empty()).then_some(text),
            until: None,
        };
        run(shell, command, move |()| shell.say("Saved"));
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
        <Choice label="Status" options value=status on_change=choose />
        <form class="inline" on:submit=tell>
            <TextField label="Status text" value=says required=false />
            <button class="button" type="submit">
                "Save the status"
            </button>
        </form>
    }
}
