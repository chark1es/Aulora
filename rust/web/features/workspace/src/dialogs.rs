//! The dialogs that the list of channels and the header of a channel open. Most
//! visits need none of them, so they are a part of the client of their own, and
//! come when the first one is opened.
use crate::{
    categories::CategorySettings,
    channels::{ChannelPeople, ChannelSettings, NewChannel},
    picker::NewConversation,
    workspace,
};
use aulora_api::Id;
use aulora_web_identity::StatusForm;
use aulora_web_shell::on_first_use;
use aulora_web_ui::Dialog;
use leptos::prelude::*;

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

/// What the part draws: the dialog that is in the context.
pub fn dialog() -> AnyView {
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
