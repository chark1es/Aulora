//! The dialogs that the list of channels and the header of a channel open, and the
//! search for people that others have in theirs. Most visits need none of them, so
//! they are a part of the client of their own, and come when the first is opened.
use crate::{
    categories::CategorySettings,
    channels::{ChannelPeople, ChannelSettings, NewChannel},
    picker::{NewConversation, PeoplePicker},
    workspace,
};
use aulora_api::Id;
use aulora_web_identity::StatusForm;
use aulora_web_shell::{on_first_use, piece};
use aulora_web_ui::{Dialog, once_drawn};
use leptos::{html, prelude::*};
use std::collections::BTreeSet;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

/// Which dialog, and what opens it.
#[derive(Clone)]
pub enum LateDialog {
    NewConversation {
        open: RwSignal<bool>,
    },
    /// `within` is the category that is chosen when it opens.
    NewChannel {
        open: RwSignal<bool>,
        within: RwSignal<Option<Id>>,
    },
    ChannelPeople {
        open: RwSignal<bool>,
        channel: Id,
    },
    ChannelSettings {
        open: RwSignal<bool>,
        channel: Id,
    },
    /// `deleting` asks before it deletes, also without the settings.
    Category {
        open: RwSignal<bool>,
        deleting: RwSignal<bool>,
        category: Id,
    },
    Status {
        open: RwSignal<bool>,
    },
}

/// What the search for people gets, through the context.
#[derive(Clone, Copy)]
struct Choosing {
    chosen: RwSignal<BTreeSet<Id>>,
    first: bool,
}

/// The members of the workspace, to choose from in a dialog that is there already.
/// If it is the `first` thing in it, its field gets the focus.
pub fn choose_people(chosen: RwSignal<BTreeSet<Id>>, first: bool) -> AnyView {
    let workspace = workspace();
    // The context is only for what is in here.
    (move || {
        provide_context(Choosing { chosen, first });
        piece(workspace.shell(), workspace.dialogs, "stack")
    })
    .into_any()
}

fn people(Choosing { chosen, first }: Choosing) -> AnyView {
    let node = NodeRef::<html::Div>::new();
    if first {
        once_drawn(move || {
            let field = node.try_get_untracked().flatten();
            let field = field.and_then(|node| node.query_selector("input").ok().flatten());
            // Unless someone has gone somewhere while it was loading.
            let focused = document().active_element();
            let free = focused.is_none_or(|own| own.matches("body, dialog, button") == Ok(true));
            let field = field.filter(|_| free);
            if let Some(field) = field.and_then(|field| field.dyn_into::<HtmlElement>().ok()) {
                let _ = field.focus();
            }
        });
    }
    view! {
        <div class="stack" node_ref=node>
            <PeoplePicker chosen />
        </div>
    }
    .into_any()
}

/// Draws nothing until the dialog is opened for the first time.
pub fn late(dialog: LateDialog) -> AnyView {
    let opens = match &dialog {
        LateDialog::Category { open, deleting, .. } => vec![*open, *deleting],
        LateDialog::NewConversation { open }
        | LateDialog::NewChannel { open, .. }
        | LateDialog::ChannelPeople { open, .. }
        | LateDialog::ChannelSettings { open, .. }
        | LateDialog::Status { open } => vec![*open],
    };
    let workspace = workspace();
    let needs = move || provide_context(dialog.clone());
    on_first_use(workspace.shell(), workspace.dialogs, opens, Box::new(needs))
}

/// What the part draws: the dialog that is in the context, or the search.
pub fn dialog() -> AnyView {
    if let Some(choosing) = use_context::<Choosing>() {
        return people(choosing);
    }
    let Some(dialog) = use_context::<LateDialog>() else {
        return ().into_any();
    };
    match dialog {
        LateDialog::NewConversation { open } => view! { <NewConversation open /> }.into_any(),
        LateDialog::NewChannel { open, within } => view! { <NewChannel open within /> }.into_any(),
        LateDialog::ChannelPeople { open, channel } => {
            view! { <ChannelPeople open channel /> }.into_any()
        }
        LateDialog::ChannelSettings { open, channel } => {
            view! { <ChannelSettings open channel /> }.into_any()
        }
        LateDialog::Category {
            open,
            deleting,
            category,
        } => view! { <CategorySettings category open deleting /> }.into_any(),
        LateDialog::Status { open } => {
            let shell = workspace().shell();
            view! {
                <Dialog open title="Your status">
                    <StatusForm shell />
                </Dialog>
            }
            .into_any()
        }
    }
}
