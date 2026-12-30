use crate::{fresh_id, once_drawn};
use leptos::{children::ChildrenFn, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlTextAreaElement};

/// Where someone was writing before a dialog took the focus. When it closes, Chromium gives
/// the focus back without the selection, and whatever comes next would be written at the
/// beginning.
struct Caret {
    field: HtmlTextAreaElement,
    text: String,
    selected: (u32, u32),
}

impl Caret {
    fn here() -> Option<Self> {
        let field: HtmlTextAreaElement = document().active_element()?.dyn_into().ok()?;
        let start = field.selection_start().ok().flatten()?;
        let end = field.selection_end().ok().flatten()?;
        Some(Self {
            text: field.value(),
            selected: (start, end),
            field,
        })
    }

    /// Only if nothing has changed there meanwhile.
    fn restore(&self) {
        let field: &Element = &self.field;
        let is_back = document().active_element().as_ref() == Some(field);
        if is_back && self.field.value() == self.text {
            let (start, end) = self.selected;
            let _ = self.field.set_selection_range(start, end);
        }
    }
}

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
    let caret = StoredValue::new_local(None::<Caret>);
    let restore = move || {
        if let Some(caret) = caret.try_update_value(Option::take).flatten() {
            caret.restore();
        }
    };
    Effect::new(move |_| {
        if !open.get() {
            // At once: the page behind it takes no focus and no typing before.
            if let Some(dialog) = node.get_untracked().filter(|dialog| dialog.open()) {
                dialog.close();
                restore();
            }
            return;
        }
        // The content is there by then, so its first field gets the focus.
        once_drawn(move || {
            let Some(dialog) = node.try_get_untracked().flatten() else {
                return;
            };
            if open.try_get_untracked() == Some(true) && !dialog.open() {
                caret.set_value(Caret::here());
                let _ = dialog.show_modal();
            }
        });
    });
    let named = id.clone();
    view! {
        <dialog node_ref=node aria-labelledby=named on:close=move |_| {
            open.set(false);
            // Escape closes it without asking.
            restore();
        }>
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

/// The same about something that others can change until the yes. `about` stands for what the person
/// sees of it, such as its revision. It is asked when the question appears, and `on_yes` gets it. So
/// hand it on to whoever compares it, and never act on what is there by then.
#[component]
pub fn Question<T: Clone + Send + Sync + 'static>(
    open: RwSignal<bool>,
    #[prop(into)] title: Signal<String>,
    #[prop(into)] text: Signal<String>,
    #[prop(into)] action: Signal<String>,
    about: Callback<(), T>,
    on_yes: Callback<T>,
) -> impl IntoView {
    let seen = StoredValue::new(None::<T>);
    Effect::new(move |_| {
        if open.get() {
            seen.set_value(Some(untrack(move || about.run(()))));
        }
    });
    let sure = Callback::new(move |()| {
        if let Some(seen) = seen.get_value() {
            on_yes.run(seen);
        }
    });
    view! { <Confirm open title text action on_yes=sure /> }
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
