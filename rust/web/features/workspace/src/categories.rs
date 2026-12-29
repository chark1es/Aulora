//! One category: its name, its exceptions, and deleting it.
use crate::{channels::Overrides, workspace};
use aulora_api::{
    Id,
    access::{DeleteCategory, RenameCategory, Scope},
};
use aulora_web_identity::run;
use aulora_web_ui::{Confirm, Dialog, Text, TextField};
use leptos::prelude::*;

/// `deleting` asks before it deletes, also without the other dialog.
#[component]
pub fn CategorySettings(
    category: Id,
    open: RwSignal<bool>,
    deleting: RwSignal<bool>,
) -> impl IntoView {
    let shell = workspace().shell();
    let id = StoredValue::new(category);
    let title = Text::new("");
    let now = Memo::new(move |_| {
        workspace().categories().with(|all| {
            let own = all.iter().find(|own| id.with_value(|id| own.id == *id));
            own.map(|own| own.name.clone())
        })
    });
    Effect::new(move |was_open: Option<bool>| {
        let is_open = open.get();
        if let Some(name) = now.get().filter(|_| is_open) {
            if was_open == Some(true) {
                title.follow(name);
            } else {
                title.reset(name);
            }
        }
        is_open
    });
    shell.protect(Signal::derive(move || open.get() && title.is_changed()));
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // Both names stand there while somebody has to choose.
        let Some(name) = title.ready() else { return };
        let command = RenameCategory {
            category: id.get_value(),
            name,
            before: Some(title.seen()),
        };
        run(shell, command, move |()| {
            open.try_set(false);
        });
    };
    view! {
        <Dialog open title="Category">
            <form class="inline" on:submit=rename>
                <TextField label="Name" value=title.value />
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
            {title.meanwhile()}
            <Overrides scope=Scope::Category(id.get_value()) />
            <button class="button danger" type="button" on:click=move |_| deleting.set(true)>
                "Delete this category"
            </button>
        </Dialog>
        <Confirm
            open=deleting
            title="Delete this category?"
            text="Its channels stay, without a category."
            action="Delete"
            on_yes=Callback::new(move |()| {
                let category = id.get_value();
                run(shell, DeleteCategory { category }, move |()| {
                    open.try_set(false);
                });
            })
        />
    }
}
