use crate::fresh_id;
use leptos::{
    html::{ElementType, Input, Textarea},
    prelude::*,
};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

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

/// A labelled text field whose text is in `value`. It can be drawn more than
/// once, because its ID is its own.
#[component]
pub fn TextField(
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(default = "text")] kind: &'static str,
    #[prop(default = "off")] autocomplete: &'static str,
    #[prop(default = true)] required: bool,
    #[prop(optional)] hint: &'static str,
    #[prop(optional)] node: NodeRef<Input>,
) -> impl IntoView {
    let id = fresh_id("field");
    let hint_id = format!("{id}-hint");
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <input
                id=id
                type=kind
                autocomplete=autocomplete
                required=required
                node_ref=node
                prop:value=move || value.get()
                on:input=move |event| value.set(event_target_value(&event))
                aria-describedby=(!hint.is_empty()).then(|| hint_id.clone())
            />
            {(!hint.is_empty())
                .then(|| view! { <p class="hint" id=hint_id>{hint}</p> })}
        </div>
    }
}

/// The same for several lines.
#[component]
pub fn TextArea(
    #[prop(into)] label: String,
    value: RwSignal<String>,
    #[prop(optional)] node: NodeRef<Textarea>,
) -> impl IntoView {
    let id = fresh_id("field");
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <textarea
                id=id
                rows="3"
                autocomplete="off"
                node_ref=node
                prop:value=move || value.get()
                on:input=move |event| value.set(event_target_value(&event))
            ></textarea>
        </div>
    }
}

thread_local! {
    /// Belongs to nothing that is drawn, so it stays as long as the page.
    static REFUSED: ArcRwSignal<u32> = ArcRwSignal::new(0);
}

/// Every [`Toggle`] and [`Choice`] shows again what is true. The browser has
/// changed them with the click, so call this when a change was refused. One that
/// is still on its way shows the old state until it has arrived.
pub fn set_back() {
    REFUSED.with(|refused| refused.update(|n| *n = n.wrapping_add(1)));
}

fn follow_refusals() {
    REFUSED.with(Track::track);
}

/// A checkbox with its label. `on_change` decides what becomes of the click, and
/// [`set_back`] shows `checked` again.
#[component]
pub fn Toggle(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] checked: Signal<bool>,
    #[prop(into)] on_change: Callback<bool>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <label class="toggle">
            <input
                type="checkbox"
                autocomplete="off"
                prop:checked=move || {
                    follow_refusals();
                    checked.get()
                }
                disabled=move || disabled.get()
                on:change=move |event| on_change.run(event_target_checked(&event))
            />
            <span>{move || label.get()}</span>
        </label>
    }
}

/// A labelled choice from a list of value and text. `off` is a value that nobody can choose now,
/// and `hint` says why, or what else to know before.
#[component]
pub fn Choice(
    #[prop(into)] label: String,
    #[prop(into)] options: Signal<Vec<(String, String)>>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_change: Callback<String>,
    #[prop(optional, into)] off: Signal<Option<&'static str>>,
    #[prop(optional, into)] hint: Signal<Option<String>>,
) -> impl IntoView {
    let id = fresh_id("choice");
    let hint_id = format!("{id}-hint");
    let described_by = hint_id.clone();
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <select
                id=id
                autocomplete="off"
                aria-describedby=move || hint.with(Option::is_some).then(|| described_by.clone())
                on:change=move |event| on_change.run(event_target_value(&event))
            >
                {move || {
                    options
                        .get()
                        .into_iter()
                        .map(|(id, text)| {
                            let (own, this) = (id.clone(), id.clone());
                            view! {
                                <option
                                    value=id
                                    disabled=move || off.get() == Some(this.as_str())
                                    prop:selected=move || {
                                        follow_refusals();
                                        value.get() == own
                                    }
                                >
                                    {text}
                                </option>
                            }
                        })
                        .collect_view()
                }}
            </select>
            {move || {
                let hint_id = hint_id.clone();
                hint.get().map(|hint| view! { <p class="hint" id=hint_id>{hint}</p> })
            }}
        </div>
    }
}

/// Call this with a field when its text is sent, and what it returns once the server has
/// taken that. It empties the field. The server can answer seconds later, and what was typed
/// meanwhile stays.
pub fn empties(field: RwSignal<String>) -> impl FnOnce() + 'static {
    let sent = field.get_untracked();
    move || {
        if field.try_with_untracked(|now| *now == sent) == Some(true) {
            field.set(String::new());
        }
    }
}

/// For a field that a click brings up. Set what this returns to true before the
/// field is drawn, and it gets the focus once, in the same turn of the browser.
/// A frame later would be too late: the first letters would go nowhere.
pub fn focus_when_drawn<E>(node: NodeRef<E>) -> StoredValue<bool>
where
    E: ElementType + 'static,
    E::Output: JsCast + Clone + 'static,
{
    let wanted = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(field) = node.get() else { return };
        if wanted.get_value() {
            wanted.set_value(false);
            let _ = field.unchecked_into::<HtmlElement>().focus();
        }
    });
    wanted
}
