use aulora_web_theme::Icon;
use leptos::prelude::*;

/// Draws one of the [`icons`](crate::icons) in the size and color of the text. Screen
/// readers skip it, so something beside it has to have words.
pub fn icon(icon: Icon) -> AnyView {
    view! {
        <svg class="icon" aria-hidden="true">
            <use href=icon.address() />
        </svg>
    }
    .into_any()
}

/// In place of a list that has nothing in it.
pub fn empty(of: Icon, text: &'static str) -> AnyView {
    view! {
        <div class="empty">
            {icon(of)} <p>{text}</p>
        </div>
    }
    .into_any()
}

/// A button that shows only an icon. Its label is read out, and is its tip.
#[component]
pub fn IconButton(
    icon: Icon,
    #[prop(into)] label: Signal<String>,
    on_click: Callback<()>,
    /// It opens a dialog.
    #[prop(optional)]
    dialog: bool,
) -> impl IntoView {
    view! {
        <button
            class="icon-button"
            type="button"
            aria-label=move || label.get()
            data-tip=move || label.get()
            aria-haspopup=dialog.then_some("dialog")
            on:click=move |_| on_click.run(())
        >
            {self::icon(icon)}
        </button>
    }
}
