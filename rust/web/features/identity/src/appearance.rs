//! How the client looks in this browser, the same for every account here.
use aulora_web_shell::ThemePicker;
use leptos::prelude::*;

/// As 1.x called it, so whoever chose a side there keeps it. `boot.js` reads it before the
/// first paint.
const SIDE: &str = "aulora.messageAlignment.v1";
/// On the page itself, where the style sheet looks for it.
const ATTRIBUTE: &str = "data-own-side";

fn is_right() -> bool {
    let root = document().document_element();
    root.and_then(|root| root.get_attribute(ATTRIBUTE))
        .as_deref()
        == Some("right")
}

fn choose(side: &str) {
    if let Some(root) = document().document_element() {
        let _ = root.set_attribute(ATTRIBUTE, side);
    }
    if let Ok(Some(storage)) = window().local_storage() {
        let _ = storage.set_item(SIDE, side);
    }
}

#[component]
pub(crate) fn Appearance() -> impl IntoView {
    let chosen = RwSignal::new(if is_right() { "right" } else { "left" });
    let one = move |side: &'static str, label: &'static str| {
        view! {
            <label>
                <input
                    type="radio"
                    autocomplete="off"
                    name="own-side"
                    value=side
                    prop:checked=move || chosen.get() == side
                    on:change=move |_| {
                        choose(side);
                        chosen.set(side);
                    }
                />
                {label}
            </label>
        }
    };
    view! {
        <ThemePicker />
        <fieldset class="choices">
            <legend>"Your own messages"</legend>
            {one("left", "On the left, like all others")}
            {one("right", "On the right")}
        </fieldset>
    }
}
