//! What the dialogs of messages show. Most visits need none of them, so they are in a
//! part of the client that comes when the first one is opened, together with the
//! dialogs of channels. Whatever someone can type into at once is not in here: a
//! field that comes later loses the first letters.
use crate::{
    actions::{Actions, MessageDialogs},
    channel_menu::PinList,
    parts,
    search::{Hits, Hunt},
};
use aulora_api::Id;
use aulora_web_notices::ChannelNotices;
use aulora_web_shell::{Shell, on_first_use};
use aulora_web_ui::Dialog;
use aulora_web_workspace::workspace;
use leptos::prelude::*;

/// What the part has to draw. It finds this in the context.
#[derive(Clone)]
pub(crate) enum Late {
    /// The results in the dialog of a search.
    Hits(Hunt),
    Pins {
        open: RwSignal<bool>,
        channel: Id,
        show: Callback<Id>,
    },
    /// How much someone hears of a channel.
    Notices {
        open: RwSignal<bool>,
        channel: Id,
        /// What the channel is called.
        title: Signal<String>,
    },
    /// What can be done with one message, correcting it, and deleting it.
    /// In a box, because it is many times as large as the others.
    Message(Box<Actions>),
}

/// Draws nothing until one of `opens` is true for the first time.
pub(crate) fn late(shell: Shell, opens: Vec<RwSignal<bool>>, what: Late) -> AnyView {
    let needs = move || provide_context(what.clone());
    on_first_use(shell, parts().dialogs, opens, Box::new(needs))
}

/// What the part draws.
pub fn dialog() -> AnyView {
    match use_context::<Late>() {
        Some(Late::Hits(hunt)) => view! { <Hits hunt /> }.into_any(),
        Some(Late::Pins {
            open,
            channel,
            show,
        }) => view! { <PinList open channel show /> }.into_any(),
        Some(Late::Notices {
            open,
            channel,
            title,
        }) => {
            let shell = workspace().shell();
            let title = Signal::derive(move || format!("Notifications of {}", title.get()));
            view! {
                <Dialog open title>
                    <ChannelNotices shell channel=channel.clone() />
                </Dialog>
            }
            .into_any()
        }
        Some(Late::Message(actions)) => {
            let actions = *actions;
            view! { <MessageDialogs actions /> }.into_any()
        }
        None => ().into_any(),
    }
}
