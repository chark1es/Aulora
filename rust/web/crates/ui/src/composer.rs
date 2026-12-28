use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*};

/// Whether this key sends. The Enter that accepts a composition never does:
/// WebKit ends the composition first and marks that Enter only with 229.
pub fn sends(event: &KeyboardEvent) -> bool {
    event.key() == "Enter"
        && !event.is_composing()
        && event.key_code() != 229
        && !(event.shift_key() || event.ctrl_key() || event.alt_key() || event.meta_key())
}

/// The browser owns the text while it is edited. `draft` follows it, and
/// writes back only when the two differ, which would end a composition.
#[component]
pub fn Composer(
    #[prop(into)] label: Signal<String>,
    draft: RwSignal<String>,
    on_send: Callback<()>,
    #[prop(optional)] node: NodeRef<Textarea>,
) -> impl IntoView {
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
            <textarea
                rows="1"
                aria-label=label
                enterkeyhint="send"
                node_ref=node
                on:input=move |event| draft.set(event_target_value(&event))
                on:keydown=move |event| {
                    if sends(&event) {
                        event.prevent_default();
                        on_send.run(());
                    }
                }
            ></textarea>
            <button class="button primary" type="submit">"Send"</button>
        </form>
    }
}
