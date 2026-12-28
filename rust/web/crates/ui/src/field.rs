use leptos::{html::Input, prelude::*};

/// A labelled text field. `problem` is tied to it, so a reader hears it with
/// the field.
#[component]
pub fn Field(
    id: &'static str,
    label: &'static str,
    #[prop(default = "text")] kind: &'static str,
    #[prop(default = "off")] autocomplete: &'static str,
    #[prop(into)] problem: Signal<Option<String>>,
    #[prop(optional)] node: NodeRef<Input>,
) -> impl IntoView {
    let described = format!("{id}-problem");
    let described_by = described.clone();
    view! {
        <div class="field">
            <label for=id>{label}</label>
            <input
                id=id
                name=id
                type=kind
                autocomplete=autocomplete
                required=true
                node_ref=node
                aria-invalid=move || problem.with(Option::is_some).to_string()
                aria-describedby=move || problem.with(Option::is_some).then(|| described_by.clone())
            />
            <p class="problem" id=described>{move || problem.get()}</p>
        </div>
    }
}
