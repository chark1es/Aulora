use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*};

/// Whether this key belongs to an input method, such as the Enter that accepts a word.
/// WebKit ends the composition first and marks that Enter only with 229.
pub fn composes(event: &KeyboardEvent) -> bool {
    event.is_composing() || event.key_code() == 229
}

/// Whether this key sends. The Enter that accepts a composition never does.
pub fn sends(event: &KeyboardEvent) -> bool {
    event.key() == "Enter"
        && !composes(event)
        && !(event.shift_key() || event.ctrl_key() || event.alt_key() || event.meta_key())
}

/// What a view adds to a composer, such as suggestions for a name.
#[derive(Clone, Copy)]
pub struct Assist {
    /// Sees each key first. `true` means that it was used up.
    pub key: Callback<KeyboardEvent, bool>,
    /// The caret moved, or the text changed. In UTF-16 units.
    pub caret: Callback<u32>,
    /// The ID of the list of suggestions while it is shown.
    pub list: Signal<Option<String>>,
    /// The ID of the chosen suggestion in it.
    pub chosen: Signal<Option<String>>,
}

/// The browser owns the text while it is edited. `draft` follows it, and
/// writes back only when the two differ, which would end a composition.
#[component]
pub fn Composer(
    #[prop(into)] label: Signal<String>,
    draft: RwSignal<String>,
    on_send: Callback<()>,
    #[prop(optional)] node: NodeRef<Textarea>,
    #[prop(optional)] assist: Option<Assist>,
    #[prop(default = "Send")] action: &'static str,
) -> impl IntoView {
    let caret = move || {
        if let (Some(assist), Some(area)) = (assist, node.get_untracked())
            && let Ok(Some(caret)) = area.selection_end()
        {
            assist.caret.run(caret);
        }
    };
    Effect::new(move |_| {
        let text = draft.get();
        if let Some(area) = node.get()
            && area.value() != text
        {
            area.set_value(&text);
        }
    });
    view! {
        <form
            class="composer"
            on:submit=move |event| {
                event.prevent_default();
                on_send.run(());
                if let Some(area) = node.get_untracked() {
                    let _ = area.focus();
                }
            }
        >
            // Off, or a browser may put a text back that was taken away.
            <textarea
                rows="1"
                autocomplete="off"
                aria-label=label
                enterkeyhint="send"
                node_ref=node
                aria-autocomplete=assist.map(|_| "list")
                aria-controls=move || assist.and_then(|a| a.list.get())
                aria-activedescendant=move || assist.and_then(|a| a.chosen.get())
                on:input=move |event| {
                    draft.set(event_target_value(&event));
                    caret();
                }
                on:keyup=move |_| caret()
                on:click=move |_| caret()
                on:keydown=move |event| {
                    if assist.is_some_and(|a| a.key.run(event.clone())) {
                        event.prevent_default();
                    } else if sends(&event) {
                        event.prevent_default();
                        on_send.run(());
                    }
                }
            ></textarea>
            <button class="button primary" type="submit">{action}</button>
        </form>
    }
}
