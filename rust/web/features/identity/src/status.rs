//! What this account wants others to see of its presence.
use crate::run;
use aulora_api::{
    Code,
    people::{Choice as Wanted, GetStatus, SetStatus, SetStatusText},
};
use aulora_web_shell::{Shell, failed};
use aulora_web_ui::{Choice, Text, TextField};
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
    let unread = RwSignal::new(None::<String>);
    let look = move || {
        spawn_local(async move {
            let why = match shell.http().ask(&GetStatus {}).await {
                Ok(found) => {
                    let own = CHOICES.iter().find(|(.., choice)| *choice == found.choice);
                    status.follow(own.map_or("automatic", |own| own.0).to_owned());
                    let text = found.presence.text.map(|text| text.text);
                    says.follow(text.unwrap_or_default());
                    None
                }
                Err(failure) => {
                    let later = matches!(failure.code, Code::Unavailable | Code::RateLimited);
                    // Otherwise it is someone who isn't a member yet, and has none.
                    later.then_some(failure.message)
                }
            };
            unread.try_set(why);
        });
    };
    look();
    let tell = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let typed = says.value.get_untracked();
        let text = typed.trim().to_owned();
        let command = SetStatusText {
            text: (!text.is_empty()).then_some(text),
            until: None,
        };
        run(shell, command, move |()| {
            says.saved(typed);
            shell.say("Saved");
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
            status.value.try_set(id);
        });
    });
    view! {
        {failed(shell, move || unread.get(), look)}
        <Choice label="Status" options value=status.value on_change=choose />
        <form class="inline" on:submit=tell>
            <TextField label="Status text" value=says.value required=false />
            <button class="button" type="submit">
                "Save the status"
            </button>
        </form>
    }
}
