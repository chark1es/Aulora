//! What can be done with one message, in one dialog. It works the same with a
//! mouse, a keyboard and a finger. The menu of a right click offers the same.
use crate::{
    dialogs::{Late, late},
    line::Line,
    reactors::ReactorList,
    room::Room,
    shelf::edit_slot,
};
use aulora_api::{
    Id,
    chat::{Delete, Edit, Message, Pin, React},
};
use aulora_client_chat::{Rights, text};
use aulora_web_identity::{act, run};
use aulora_web_shell::{Draft, Rewrite, Route};
use aulora_web_ui::{
    Confirm, Dialog, For, Icon, IconButton, Menu, MenuItem, Show, TextArea, icons, once_drawn,
};
use aulora_web_workspace::{EmojiPicker, chat_stream, copy, emojis, workspace};
use leptos::{
    ev::{MouseEvent, SubmitEvent},
    html::Textarea,
    prelude::*,
    task::spawn_local,
};

/// How many emojis are offered before the picker.
const QUICK: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Reply,
    OpenThread,
    Edit,
    Pin,
    Unpin,
    Reactions,
    CopyText,
    CopyLink,
    Delete,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Reply => "Reply",
            Self::OpenThread => "Open thread",
            Self::Edit => "Edit",
            Self::Pin => "Pin",
            Self::Unpin => "Unpin",
            Self::Reactions => "Who reacted",
            Self::CopyText => "Copy text",
            Self::CopyLink => "Copy link",
            Self::Delete => "Delete",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Reply => icons::REPLY,
            Self::OpenThread => icons::COMMENT,
            Self::Edit => icons::EDIT,
            Self::Pin | Self::Unpin => icons::PIN,
            Self::Reactions => icons::PEOPLE,
            Self::CopyText => icons::COPY,
            Self::CopyLink => icons::LINK,
            Self::Delete => icons::TRASH,
        }
    }
}

/// The dialogs and the menu of one view. A copy refers to the same ones.
#[derive(Clone, Copy)]
pub struct Actions {
    room: Room,
    in_thread: bool,
    message: RwSignal<Option<Message>>,
    choosing: RwSignal<bool>,
    editing: RwSignal<bool>,
    deleting: RwSignal<bool>,
    /// Shows who reacted.
    reacted: RwSignal<bool>,
    menu: Menu,
    /// The message that the next one replies to.
    pub quoting: RwSignal<Option<Message>>,
    /// Where someone writes. A reply takes the focus there.
    pub writing: NodeRef<Textarea>,
}

impl Actions {
    pub fn new(room: Room, in_thread: bool) -> Self {
        Self {
            room,
            in_thread,
            message: RwSignal::new(None),
            choosing: RwSignal::new(false),
            editing: RwSignal::new(false),
            deleting: RwSignal::new(false),
            reacted: RwSignal::new(false),
            menu: Menu::default(),
            quoting: RwSignal::new(None),
            writing: NodeRef::new(),
        }
    }

    pub fn open(&self, message: Message) {
        self.message.set(Some(message));
        self.choosing.set(true);
    }

    /// For the `contextmenu` event of a timeline.
    pub fn asked(&self, line: Line, event: &MouseEvent) {
        let Some((number, row)) = line.rows.asked(event) else {
            return;
        };
        let message = line.message(number);
        let Some(message) = message.filter(|m| m.deleted_at.is_none()) else {
            return;
        };
        let actions = *self;
        let name = workspace().name(&message.author);
        self.message.set(Some(message));
        let mut items = vec![];
        if untrack(|| self.may(|rights, message| rights.react(message).is_ok())) {
            let react = move || actions.choosing.set(true);
            items.push(MenuItem::new("Add a reaction", react).icon(icons::ADD_REACTION));
        }
        items.extend(untrack(|| self.offered()).into_iter().map(|action| {
            MenuItem::new(action.name(), move || actions.choose(action))
                .icon(action.icon())
                .danger(action == Action::Delete)
        }));
        let label = format!("Actions for the message by {name}");
        self.menu.open(event, &row, label, items);
    }

    fn id(&self) -> Option<Id> {
        self.message
            .with_untracked(|m| m.as_ref().map(|m| m.id.clone()))
    }

    /// Asks the shared rules about the message.
    fn may(&self, ask: fn(Rights<'_>, &Message) -> bool) -> bool {
        self.message.with(|m| {
            let m = m.as_ref()?;
            self.room.rights(|rights| ask(rights, m))
        }) == Some(true)
    }

    fn offered(&self) -> Vec<Action> {
        let threads = !self.in_thread
            && self.may(|r, m| m.system.is_none() && (m.replies.is_some() || r.reply(m).is_ok()));
        let (pinned, words, reacted) = self.message.with(|m| {
            let m = m.as_ref();
            let reacted = m.is_some_and(|m| !m.reactions.is_empty());
            let words = m.and_then(|m| m.body.as_ref());
            let pinned = m.is_some_and(|m| m.pinned_at.is_some());
            (
                pinned,
                words.is_some_and(|words| !words.is_empty()),
                reacted,
            )
        });
        let pin = if pinned { Action::Unpin } else { Action::Pin };
        [
            (Action::Reply, self.may(|r, _| r.send().is_ok())),
            (Action::OpenThread, threads),
            (Action::Edit, self.may(|r, m| r.edit(m).is_ok())),
            (pin, self.may(|r, m| r.pin(m).is_ok())),
            (Action::Reactions, reacted),
            (Action::CopyText, words),
            (Action::CopyLink, true),
            (Action::Delete, self.may(|r, m| r.delete(m).is_ok())),
        ]
        .into_iter()
        .filter_map(|(action, offered)| offered.then_some(action))
        .collect()
    }

    fn choose(&self, action: Action) {
        self.choosing.set(false);
        let Some(message) = self.message.get_untracked() else {
            return;
        };
        let (room, shell) = (self.room, self.room.shell);
        match action {
            Action::Reply => {
                self.quoting.set(Some(message));
                let writing = self.writing;
                // Closing the dialog gives the focus back first.
                once_drawn(move || {
                    if let Some(area) = writing.try_get_untracked().flatten() {
                        let _ = area.focus();
                    }
                });
            }
            Action::OpenThread => room.open_thread(message.id),
            Action::Edit => self.editing.set(true),
            Action::Pin | Action::Unpin => {
                let pinned = action == Action::Pin;
                let message = message.id;
                run(shell, Pin { message, pinned }, |()| {});
            }
            Action::Reactions => self.reacted.set(true),
            Action::CopyText => copy(shell, message.body.unwrap_or_default()),
            Action::CopyLink => {
                let route = Route::Message {
                    channel: room.id(),
                    message: message.id,
                };
                if let Ok(origin) = window().location().origin() {
                    copy(shell, format!("{origin}{route}"));
                }
            }
            Action::Delete => self.deleting.set(true),
        }
    }
}

/// The menu is here at once, and the dialogs come with the first one that is opened.
#[component]
pub fn ActionDialogs(actions: Actions) -> impl IntoView {
    let opens = vec![
        actions.choosing,
        actions.editing,
        actions.deleting,
        actions.reacted,
    ];
    let dialogs = late(actions.room.shell, opens, Late::Message(Box::new(actions)));
    view! {
        {actions.menu.draw()}
        {dialogs}
    }
}

/// Only for the part: see `dialogs.rs`.
#[component]
pub(crate) fn MessageDialogs(actions: Actions) -> impl IntoView {
    let Actions {
        room,
        message,
        choosing,
        editing,
        deleting,
        reacted,
        ..
    } = actions;
    let shell = room.shell;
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
    view! {
        <Dialog open=choosing title="Message">
            <Show when=move || actions.may(|r, m| r.react(m).is_ok())>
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
                <For each=move || actions.offered() key=|action| *action let(action)>
                    <button
                        class="button"
                        class:danger=action == Action::Delete
                        type="button"
                        on:click=move |_| actions.choose(action)
                    >
                        {action.name()}
                    </button>
                </For>
            </div>
        </Dialog>
        <EmojiPicker open=picking on_choose=Callback::new(react) />
        <ReactorList shell open=reacted message />
        <Dialog open=editing title="Edit message">
            <Correction actions />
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

/// Another text for a message. It is kept like a draft until it is saved or discarded.
#[component]
fn Correction(actions: Actions) -> impl IntoView {
    let Actions {
        room,
        message,
        editing,
        ..
    } = actions;
    let shell = room.shell;
    let Some(own) = message.get_untracked() else {
        return ().into_any();
    };
    let has_files = !own.attachments.is_empty();
    let draft = Draft::new(shell, chat_stream(&room.id()), edit_slot(&own.id));
    let id = StoredValue::new(own.id);
    let rewrite = Rewrite::new(draft, own.body.unwrap_or_default());
    let problem = RwSignal::new(None::<String>);
    let save = move |event: SubmitEvent| {
        event.prevent_default();
        let body = rewrite
            .text
            .with_untracked(|text| text::trimmed(text).to_owned());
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
        let (message, saved) = (id.get_value(), rewrite.when_saved());
        spawn_local(async move {
            if act(shell, &Edit { message, body }).await.is_some() {
                saved();
                editing.try_set(false);
            }
        });
    };
    view! {
        <form on:submit=save>
            {rewrite
                .is_restored
                .then(|| {
                    view! { <p class="hint">"You began this change earlier. It isn't saved yet."</p> }
                })}
            <TextArea label="Text" value=rewrite.text />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <div class="actions">
                <button class="button primary" type="submit">
                    "Save"
                </button>
                <Show when=move || rewrite.is_changed.get()>
                    <button class="button" type="button" on:click=move |_| rewrite.discard()>
                        "Discard my changes"
                    </button>
                </Show>
            </div>
        </form>
    }
    .into_any()
}
