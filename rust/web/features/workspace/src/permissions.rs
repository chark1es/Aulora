//! Editors for rights. `aulora-client-settings` has them in words.
use aulora_api::access::{Permission, Permissions};
use aulora_client_settings::words::{PLACE_RIGHTS, RIGHTS, about_right, right};
use aulora_web_ui::{Choice, Toggle};
use leptos::prelude::*;

fn with(set: Permissions, permission: Permission, on: bool) -> Permissions {
    let one = Permissions::of(&[permission]);
    if on { set.with(one) } else { set.without(one) }
}

/// A checkbox for each right.
#[component]
pub fn RightsEditor(rights: RwSignal<Permissions>) -> impl IntoView {
    view! {
        <fieldset class="rights">
            <legend>"Rights"</legend>
            {RIGHTS
                .into_iter()
                .flat_map(|(_, rights)| rights)
                .map(|(permission, text)| {
                    let permission = *permission;
                    let checked = Signal::derive(move || rights.get().contains(permission));
                    let change = Callback::new(move |on| {
                        rights.update(|rights| *rights = with(*rights, permission, on));
                    });
                    let about = about_right(permission);
                    view! {
                        <Toggle label=*text checked on_change=change />
                        {about.map(|about| view! { <p class="hint">{about}</p> })}
                    }
                })
                .collect_view()}
        </fieldset>
    }
}

/// For each right: as elsewhere, always, or never.
#[component]
pub fn OverrideEditor(allow: RwSignal<Permissions>, deny: RwSignal<Permissions>) -> impl IntoView {
    let options = Signal::derive(|| {
        [
            ("", "As elsewhere"),
            ("allow", "Allowed"),
            ("deny", "Refused"),
        ]
        .map(|(id, text)| (id.to_owned(), text.to_owned()))
        .to_vec()
    });
    view! {
        <div class="rights">
            {PLACE_RIGHTS
                .into_iter()
                .map(|permission| {
                    let value = Signal::derive(move || {
                        let choice = if deny.get().contains(permission) {
                            "deny"
                        } else if allow.get().contains(permission) {
                            "allow"
                        } else {
                            ""
                        };
                        choice.to_owned()
                    });
                    let change = Callback::new(move |choice: String| {
                        allow.update(|a| *a = with(*a, permission, choice == "allow"));
                        deny.update(|d| *d = with(*d, permission, choice == "deny"));
                    });
                    view! {
                        <Choice label=right(permission) options value on_change=change />
                    }
                })
                .collect_view()}
        </div>
    }
}
