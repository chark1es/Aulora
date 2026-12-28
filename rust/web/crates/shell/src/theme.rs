use leptos::prelude::*;

/// `boot.js` reads the same key before the first paint.
const KEY: &str = "aulora.theme";
const CHOICES: [(&str, &str); 3] = [
    ("dark", "Dark"),
    ("light", "Light"),
    ("system", "Match system"),
];

fn root() -> Option<web_sys::Element> {
    document().document_element()
}

fn current() -> String {
    root()
        .and_then(|r| r.get_attribute("data-theme"))
        .filter(|theme| CHOICES.iter().any(|(id, _)| id == theme))
        .unwrap_or_else(|| "dark".into())
}

/// It is the same for every account on this browser, and says nothing about them.
fn choose(theme: &str) {
    if let Some(root) = root() {
        let _ = root.set_attribute("data-theme", theme);
    }
    if let Ok(Some(storage)) = window().local_storage() {
        let _ = storage.set_item(KEY, theme);
    }
}

#[component]
pub fn ThemePicker() -> impl IntoView {
    let chosen = RwSignal::new(current());
    view! {
        <fieldset class="choices">
            <legend>"Theme"</legend>
            {CHOICES
                .map(|(id, label)| {
                    view! {
                        <label>
                            <input
                                type="radio"
                                autocomplete="off"
                                name="theme"
                                value=id
                                prop:checked=move || chosen.get() == id
                                on:change=move |_| {
                                    choose(id);
                                    chosen.set(id.into());
                                }
                            />
                            {label}
                        </label>
                    }
                })
                .collect_view()}
        </fieldset>
    }
}
