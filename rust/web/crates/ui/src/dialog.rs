use crate::{fresh_id, once_drawn};
use leptos::{children::ChildrenFn, html, prelude::*};

/// A modal dialog. It is the browser's own, so focus stays inside, Escape
/// closes it, and the focus returns to where it was. The content exists only
/// while it is open.
#[component]
pub fn Dialog(
    open: RwSignal<bool>,
    #[prop(into)] title: Signal<String>,
    children: ChildrenFn,
) -> impl IntoView {
    let node = NodeRef::<html::Dialog>::new();
    let id = fresh_id("dialog");
    Effect::new(move |_| {
        if !open.get() {
            // At once: the page behind it takes no focus and no typing before.
            if let Some(dialog) = node.get_untracked().filter(|dialog| dialog.open()) {
                dialog.close();
            }
            return;
        }
        // The content is there by then, so its first field gets the focus.
        once_drawn(move || {
            let Some(dialog) = node.try_get_untracked().flatten() else {
                return;
            };
            if open.try_get_untracked() == Some(true) && !dialog.open() {
                let _ = dialog.show_modal();
            }
        });
    });
    let named = id.clone();
    view! {
        <dialog node_ref=node aria-labelledby=named on:close=move |_| open.set(false)>
            {move || {
                let (id, children) = (id.clone(), children.clone());
                open.get()
                    .then(move || {
                        view! {
                            <div class="dialog">
                                <h2 id=id>{move || title.get()}</h2>
                                {children()}
                                <div class="actions">
                                    <button
                                        class="button"
                                        type="button"
                                        on:click=move |_| open.set(false)
                                    >
                                        "Close"
                                    </button>
                                </div>
                            </div>
                        }
                    })
            }}
        </dialog>
    }
}

/// Asks once more before something that can't be undone.
#[component]
pub fn Confirm(
    open: RwSignal<bool>,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] text: Signal<String>,
    #[prop(into)] action: Signal<String>,
    on_yes: Callback<()>,
) -> impl IntoView {
    view! {
        <Dialog open title>
            <p>{move || text.get()}</p>
            <div class="actions">
                <button
                    class="button danger"
                    type="button"
                    on:click=move |_| {
                        open.set(false);
                        on_yes.run(());
                    }
                >
                    {move || action.get()}
                </button>
            </div>
        </Dialog>
    }
}
