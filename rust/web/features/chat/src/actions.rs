//! What can be done with one message, in one dialog. It works the same with a
//! mouse, a keyboard and a finger.
use crate::room::Room;
use aulora_api::{
    Id,
    chat::{Delete, Edit, Message, Pin, React},
};
use aulora_client_chat::text;
use aulora_web_identity::{act, run};
use aulora_web_shell::Route;
use aulora_web_ui::{Confirm, Dialog, IconButton, Show, TextArea, icons, once_drawn};
use aulora_web_workspace::{EmojiPicker, copy, emojis};
use leptos::{prelude::*, task::spawn_local};

/// How many emojis are offered before the picker.
const QUICK: usize = 8;

/// The dialogs of one view. A copy refers to the same ones.
#[derive(Clone, Copy)]
pub struct Actions {
    message: RwSignal<Option<Message>>,
    choosing: RwSignal<bool>,
    editing: RwSignal<bool>,
    deleting: RwSignal<bool>,
    /// The message that the next one replies to.
    pub quoting: RwSignal<Option<Message>>,
}

impl Actions {
    pub fn new() -> Self {
        Self {
            message: RwSignal::new(None),
            choosing: RwSignal::new(false),
            editing: RwSignal::new(false),
            deleting: RwSignal::new(false),
            quoting: RwSignal::new(None),
        }
    }

    pub fn open(&self, message: Message) {
        self.message.set(Some(message));
        self.choosing.set(true);
    }

    fn id(&self) -> Option<Id> {
        self.message
            .with_untracked(|m| m.as_ref().map(|m| m.id.clone()))
    }
}

/// `after_quote` moves the focus to the composer.
#[component]
pub fn ActionDialogs(
    room: Room,
    actions: Actions,
    in_thread: bool,
    after_quote: Callback<()>,
) -> impl IntoView {
    let Actions {
        message,
        choosing,
        editing,
        deleting,
        quoting,
    } = actions;
    let shell = room.shell;
    let may = move |ask: fn(aulora_client_chat::Rights<'_>, &Message) -> bool| {
        message.with(|m| {
            let m = m.as_ref()?;
            room.rights(|rights| ask(rights, m))
        }) == Some(true)
    };
    let react = move |emoji: String| {
        if let Some(message) = actions.id() {
            choosing.set(false);
            let on = true;
            run(shell, React { message, emoji, on }, |()| {});
        }
    };
    let picking = RwSignal::new(false);
    // Read each time the dialog opens.
    let quick = move || {
        let recent = emojis().recent();
        let button = |(emoji, name): (&str, &str)| {
            let (emoji, name) = (emoji.to_owned(), name.to_owned());
            let text = emoji.clone();
            view! {
                <button
                    class="emoji"
                    type="button"
                    data-tip=name.clone()
                    aria-label=name
                    on:click=move |_| {
                        emojis().used(&emoji);
                        react(emoji.clone());
                    }
                >
                    {text}
                </button>
            }
        };
        recent.quick(QUICK).into_iter().map(button).collect_view()
    };
    let words = move || message.with(|m| m.as_ref().and_then(|m| m.body.clone()));
    let is_pinned = move || message.with(|m| m.as_ref().is_some_and(|m| m.pinned_at.is_some()));
    let link = move || {
        let message = actions.id()?;
        let channel = room.id();
        let route = Route::Message { channel, message };
        let origin = window().location().origin().ok()?;
        Some(format!("{origin}{route}"))
    };
    let edited = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(id) = actions.id() else { return };
        let body = edited.with_untracked(|text| text::trimmed(text).to_owned());
        let has_files = message
            .with_untracked(|own| own.as_ref().is_some_and(|own| !own.attachments.is_empty()));
        match text::check(&body) {
            // Files need no words.
            Err(text::Unsendable::Empty) if has_files => problem.set(None),
            Err(text::Unsendable::Empty) => {
                problem.set(Some("Write something, or delete the message.".into()));
                return;
            }
            Err(text::Unsendable::TooLong(over)) => {
                problem.set(Some(format!("This is {over} characters too long.")));
                return;
            }
            Ok(()) => problem.set(None),
        }
        spawn_local(async move {
            if act(shell, &Edit { message: id, body }).await.is_some() {
                editing.try_set(false);
            }
        });
    };
    // Closing the page in the middle of a correction asks first.
    let unsaved = Signal::derive(move || {
        editing.get() && edited.with(|e| words().as_ref().is_some_and(|w| w != e))
    });
    shell.protect(unsaved);
    view! {
        <Dialog open=choosing title="Message">
            <Show when=move || may(|r, m| r.react(m).is_ok())>
                <div class="emojis" role="group" aria-label="Add a reaction">
                    {quick}
                    <IconButton
                        icon=icons::ADD_REACTION
                        label="Another emoji"
                        on_click=Callback::new(move |()| {
                            choosing.set(false);
                            picking.set(true);
                        })
                        dialog=true
                    />
                </div>
            </Show>
            <div class="stack">
                <Show when=move || room.rights(|r| r.send().is_ok()) == Some(true)>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            quoting.set(message.get_untracked());
                            choosing.set(false);
                            // Closing the dialog gives the focus back first.
                            once_drawn(move || {
                                after_quote.try_run(());
                            });
                        }
                    >
                        "Reply"
                    </button>
                </Show>
                <Show when=move || {
                    !in_thread
                        && may(|r, m| m.system.is_none() && (m.replies.is_some() || r.reply(m).is_ok()))
                }>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            choosing.set(false);
                            if let Some(root) = actions.id() {
                                room.open_thread(root);
                            }
                        }
                    >
                        "Open thread"
                    </button>
                </Show>
                <Show when=move || may(|r, m| r.edit(m).is_ok())>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            edited.set(words().unwrap_or_default());
                            problem.set(None);
                            choosing.set(false);
                            editing.set(true);
                        }
                    >
                        "Edit"
                    </button>
                </Show>
                <Show when=move || may(|r, m| r.pin(m).is_ok())>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            if let Some(message) = actions.id() {
                                let pinned = !is_pinned();
                                choosing.set(false);
                                run(shell, Pin { message, pinned }, |()| {});
                            }
                        }
                    >
                        {move || if is_pinned() { "Unpin" } else { "Pin" }}
                    </button>
                </Show>
                <Show when=move || words().is_some_and(|w| !w.is_empty())>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            choosing.set(false);
                            copy(shell, words().unwrap_or_default());
                        }
                    >
                        "Copy text"
                    </button>
                </Show>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        choosing.set(false);
                        if let Some(link) = link() {
                            copy(shell, link);
                        }
                    }
                >
                    "Copy link"
                </button>
                <Show when=move || may(|r, m| r.delete(m).is_ok())>
                    <button
                        class="button danger"
                        type="button"
                        on:click=move |_| {
                            choosing.set(false);
                            deleting.set(true);
                        }
                    >
                        "Delete"
                    </button>
                </Show>
            </div>
        </Dialog>
        <EmojiPicker open=picking on_choose=Callback::new(react) />
        <Dialog open=editing title="Edit message">
            <form on:submit=save>
                <TextArea label="Text" value=edited />
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
        </Dialog>
        <Confirm
            open=deleting
            title="Delete this message?"
            text="Its text, files and reactions are gone for everyone."
            action="Delete"
            on_yes=Callback::new(move |()| {
                if let Some(message) = actions.id() {
                    run(shell, Delete { message }, |()| {});
                }
            })
        />
    }
}
