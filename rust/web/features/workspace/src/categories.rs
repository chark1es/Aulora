//! One category: its name, its exceptions, and deleting it.
use crate::{channels::Overrides, workspace};
use aulora_api::{
    Id,
    access::{DeleteCategory, RenameCategory, Scope},
};
use aulora_web_identity::run;
use aulora_web_ui::{Confirm, Dialog, TextField};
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
    let title = RwSignal::new(String::new());
    Effect::new(move |_| {
        if open.get() {
            let name = workspace().categories().with_untracked(|all| {
                let own = all.iter().find(|own| id.with_value(|id| own.id == *id));
                own.map(|own| own.name.clone())
            });
            title.set(name.unwrap_or_default());
        }
    });
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = RenameCategory {
            category: id.get_value(),
            name: title.get_untracked(),
        };
        run(shell, command, move |()| {
            open.try_set(false);
        });
    };
    view! {
        <Dialog open title="Category">
            <form class="inline" on:submit=rename>
                <TextField label="Name" value=title />
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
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
