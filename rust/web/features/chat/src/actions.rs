//! What can be done with one message, in one dialog. It works the same with a
//! mouse, a keyboard and a finger. The menu of a right click offers the same.
use crate::{
    correct::{Base, Sent, Text},
    dialogs::{Late, late},
    line::Line,
    reactors::ReactorList,
    room::Room,
    shelf::edit_slot,
};
use aulora_api::{
    Id,
    chat::{Correct, Delete, Message, MessagesById, Pin, React},
};
use aulora_client_chat::{Rights, text};
use aulora_web_identity::{act, run};
use aulora_web_shell::{Draft, Route, Shell, Storage};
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

thread_local! {
    /// The last text that was sent for each message.
    static SENT: ArcRwSignal<Vec<Sent>> = ArcRwSignal::new(vec![]);
}

/// What the server says that a message says.
async fn look(shell: Shell, message: &Id) -> Option<Text> {
    let messages = vec![message.clone()];
    let found = shell.http().ask(&MessagesById { messages }).await.ok()?;
    found
        .iter()
        .find(|one| one.id == *message)
        .and_then(Text::of)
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
    let id = StoredValue::new(own.id.clone());
    let all = SENT.with(ArcRwSignal::clone);
    let on_way = all.clone();
    // Also from an editor of this message that was closed meanwhile.
    let sent = Memo::new(move |_| {
        on_way.with(|all| {
            let found = all
                .iter()
                .find(|one| id.with_value(|id| one.message == *id));
            found.cloned()
        })
    });
    let is_saving = move || sent.with(|sent| sent.as_ref().is_some_and(|sent| !sent.is_saved));
    // What the server said when somebody asked, for a list that hasn't heard of it.
    let asked = RwSignal::new(None::<Text>);
    let now = Memo::new(move |_| {
        let here = id.with_value(|id| room.text(id));
        here.into_iter()
            .chain(asked.get())
            .max_by_key(|text| text.revision)
    });
    let first = now.get_untracked().or_else(|| Text::of(&own));
    let base = RwSignal::new(Base::new(first.unwrap_or_default()));
    Effect::new(move |_| {
        let (now, sent) = (now.get(), sent.get());
        let mut next = base.get_untracked();
        if next.hears(now.as_ref(), sent.as_ref()) {
            base.set(next);
        }
    });

    let left = draft.text.get_untracked();
    let begun = sent.with_untracked(|sent| {
        base.with_untracked(|base| {
            let is_left = !left.is_empty() && base.is_changed(sent.as_ref(), &left);
            let way = sent.as_ref().filter(|sent| !sent.is_saved);
            match way {
                _ if is_left => (left.clone(), true),
                Some(way) => (way.body.clone(), false),
                None => (base.words(sent.as_ref()).to_owned(), false),
            }
        })
    });
    let (text, is_restored) = (RwSignal::new(begun.0), RwSignal::new(begun.1));
    let is_changed = Memo::new(move |_| {
        let (sent, text) = (sent.get(), text.get());
        base.with(|base| base.is_changed(sent.as_ref(), &text))
    });
    let last = StoredValue::new(left);
    Effect::new(move |_| {
        let kept = if is_changed.get() {
            text.get()
        } else {
            String::new()
        };
        let there = draft.text.get();
        if there != last.get_value() && there != kept {
            last.set_value(there.clone());
            // Nothing stands there any more once the server has it.
            if !there.is_empty() {
                // This browser says only now what it has, and what was typed since is below that.
                is_restored.set(true);
                text.set(there);
            }
            return;
        }
        last.set_value(kept.clone());
        if there != kept {
            draft.text.set(kept);
        }
    });
    // Without a store it is gone with the page.
    let storage = shell.storage();
    shell.protect(Signal::derive(move || {
        is_changed.get() && storage.get() == Storage::MemoryOnly
    }));

    // The same person can have changed it on another device, or a moderator.
    let theirs = Memo::new(move |_| {
        let (now, sent, text) = (now.get(), sent.get(), text.get());
        base.with(|base| base.theirs(now.as_ref(), sent.as_ref(), &text))
    });
    // Nobody knows any more what it said when they began, so they see what it says now.
    let earlier = move || {
        let words = sent.with(|sent| base.with(|base| base.words(sent.as_ref()).to_owned()));
        (is_restored.get() && is_changed.get()).then(|| {
            view! {
                <p class="hint">
                    "You began this change earlier. It isn't saved yet. The message says now:"
                </p>
                <p class="text">{words}</p>
            }
        })
    };
    let problem = RwSignal::new(None::<String>);
    let send = move || {
        // One after the other. What is typed meanwhile stays in the field.
        if untrack(is_saving) {
            return;
        }
        if !is_changed.get_untracked() {
            editing.set(false);
            return;
        }
        let words = text.get_untracked();
        let body = text::trimmed(&words).to_owned();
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
        let message = id.get_value();
        let now = now.get_untracked();
        let over = base.with_untracked(|base| base.over(now.as_ref()));
        // The server has the last one, and its revision isn't here yet.
        let unheard = sent.get_untracked().filter(|sent| over <= sent.over);
        let all = all.clone();
        all.update(|all| {
            all.retain(|one| one.message != message);
            all.push(Sent {
                message: message.clone(),
                over,
                body: body.clone(),
                is_saved: false,
            });
        });
        if draft.text.with_untracked(|kept| *kept != words) {
            draft.text.set(words.clone());
        }
        let forgets = draft.forgets();
        spawn_local(async move {
            let mut over = over;
            if let Some(unheard) = unheard
                && let Some(now) = look(shell, &message).await
            {
                if now.body == unheard.body {
                    over = now.revision;
                }
                // If it is from somebody else, the server refuses this.
                asked.try_set(Some(now));
            }
            let command = Correct {
                message: message.clone(),
                body,
                seen: Some(over),
            };
            let is_saved = act(shell, &command).await.is_some();
            // First, so that whoever has the same words in a field knows that they are saved.
            all.update(|all| {
                all.retain(|one| is_saved || one.message != message);
                for one in all.iter_mut().filter(|one| one.message == message) {
                    (one.over, one.is_saved) = (over, true);
                }
            });
            let in_field = text.try_get_untracked();
            match in_field {
                // Somebody else can have been first.
                Some(_) if !is_saved => {
                    let now = look(shell, &message).await;
                    if now.is_some() {
                        asked.try_set(now);
                    }
                }
                Some(in_field) if in_field == words => {
                    draft.clear();
                    editing.try_set(false);
                }
                // What was typed since is a change of what was just saved.
                Some(_) => {}
                None if is_saved => forgets(),
                None => {}
            }
        });
    };
    let send = StoredValue::new_local(send);
    let save = move |event: SubmitEvent| {
        event.prevent_default();
        if theirs.with_untracked(Option::is_none) {
            send.with_value(|send| send());
        }
    };
    let replace = move |_| {
        if let Some(now) = now.get_untracked() {
            base.update(|base| base.accepts(now));
            send.with_value(|send| send());
        }
    };
    let leave = move |_| {
        draft.clear();
        editing.set(false);
    };
    let discard = move |_| {
        let words = sent.with_untracked(|sent| {
            base.with_untracked(|base| base.words(sent.as_ref()).to_owned())
        });
        text.set(words);
    };
    view! {
        <form on:submit=save>
            {earlier} <TextArea label="Text" value=text />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <p class="hint" role="status">
                {move || if is_saving() { "Saving…" } else { "" }}
            </p>
            <Show
                when=move || theirs.with(Option::is_some)
                fallback=move || {
                    view! {
                        <div class="actions">
                            <button class="button primary" type="submit">
                                "Save"
                            </button>
                            <Show when=move || is_changed.get()>
                                <button class="button" type="button" on:click=discard>
                                    "Discard my changes"
                                </button>
                            </Show>
                        </div>
                    }
                }
            >
                <div class="theirs" role="status">
                    <p>"This message was changed somewhere else meanwhile. It says now:"</p>
                    <p class="text">{move || theirs.get()}</p>
                    <div class="actions">
                        <button class="button" type="button" on:click=replace>
                            "Replace it with mine"
                        </button>
                        <button class="button" type="button" on:click=leave>
                            "Leave it"
                        </button>
                    </div>
                </div>
            </Show>
        </form>
    }
    .into_any()
}
