//! Writing: the composer with its draft, names to choose from, the message
//! that is quoted, and what is still on its way.
use crate::{actions::Actions, outbox::outbox, room::Room, when};
use aulora_api::{
    Id,
    access::{EVERYONE, Permission, Readers},
    chat::SendMessage,
};
use aulora_client_chat::{
    Announcer, Names, Refusal, Unsent,
    text::{Unsendable, check, trimmed},
    typing::line,
};
use aulora_web_attachments::{Load, Pick, Tray};
use aulora_web_shell::Draft;
use aulora_web_ui::{Composer, IconButton, Show, icons};
use aulora_web_workspace::{EmojiPicker, Naming, Suggestions, chat_stream, workspace};
use leptos::{html::Textarea, prelude::*, task::spawn_local};
use std::time::Duration;

const STUCK: &str = "One of the files can't be sent. Try it again, or remove it.";

/// Everyone and everything that can be named in this room. Tracks them.
fn names(room: Room, readers: &[Id], in_thread: bool) -> Names {
    let workspace = workspace();
    let mass = room.rights(|r| r.mention_everyone(in_thread)) == Some(true);
    let channels = workspace.channels().get();
    Names {
        people: readers
            .iter()
            .map(|id| (id.clone(), workspace.name(id)))
            .collect(),
        roles: workspace.roles().with(|roles| {
            roles
                .iter()
                .filter(|role| role.mentionable && role.id.as_str() != EVERYONE)
                .map(|role| (role.id.clone(), role.name.clone()))
                .collect()
        }),
        channels: channels
            .into_values()
            .filter_map(|channel| Some((channel.id, channel.name?)))
            .collect(),
        categories: workspace.categories().with(|categories| {
            categories
                .iter()
                .map(|category| (category.id.clone(), category.name.clone()))
                .collect()
        }),
        everyone: mass,
        here: mass,
    }
}

#[component]
pub fn Writer(
    room: Room,
    /// The first message of the thread that this writes in.
    #[prop(optional_no_strip)]
    thread: Option<Id>,
    actions: Actions,
    node: NodeRef<Textarea>,
    tray: Tray,
) -> impl IntoView {
    let shell = room.shell;
    let root = StoredValue::new(thread);
    let thread_id = move || root.get_value();
    let slot = thread_id().map(|id| id.to_string()).unwrap_or_default();
    let draft = Draft::new(shell, chat_stream(&room.id()), slot);
    let quoting = actions.quoting;
    let problem = RwSignal::new(None::<String>);
    let also = RwSignal::new(false);
    let later = RwSignal::new(0_u32);
    let refusal = Memo::new(move |_| {
        later.track();
        let refused = room.rights(|rights| {
            let allowed = if thread_id().is_some() {
                // It changes, for example with the first reply.
                room.root.with(|root| {
                    root.as_ref()
                        .map_or(Err(Refusal::NotAllowed), |root| rights.reply(root))
                })
            } else {
                rights.send()
            };
            allowed.err()
        });
        // Without a channel there is nothing to write in either.
        refused.unwrap_or(Some(Refusal::NotAllowed))
    });

    Effect::new(move |_| {
        // Nobody sends an event when a timeout is over.
        if let Some(Refusal::Timeout(until)) = refusal.get() {
            let left = u64::try_from(until - when::now()).unwrap_or(0) + 500;
            // Browsers can't wait longer than this. It then looks again.
            let left = Duration::from_millis(left.min(1 << 30));
            set_timeout(
                move || {
                    let _ = later.try_update(|n| *n = n.wrapping_add(1));
                },
                left,
            );
        }
    });

    // Names.
    let readers = RwSignal::new(None::<Vec<Id>>);
    let asked = StoredValue::new(false);
    let ask_readers = move || {
        if asked.get_value() {
            return;
        }
        asked.set_value(true);
        let channel = room.id();
        spawn_local(async move {
            let found = shell.http().ask(&Readers { channel }).await.ok();
            if found.is_none() {
                asked.try_set_value(false);
            }
            readers.try_set(found);
        });
    };
    let known = Memo::new(move |_| {
        let readers = readers.get().unwrap_or_default();
        names(room, &readers, thread_id().is_some())
    });
    let naming = Naming::new(
        draft.text,
        node,
        known.into(),
        Callback::new(move |_| ask_readers()),
    );

    let picking = RwSignal::new(false);
    let has_channels = move || known.with(|names| !names.channels.is_empty());

    // Typing.
    let announcer = StoredValue::new(Announcer::default());
    let signal = move |now: Option<bool>| {
        if let Some(typing) = now {
            room.tell_typing(thread_id(), typing);
        }
    };
    let loaded = StoredValue::new(false);
    Effect::new(move |_| {
        let empty = draft.text.with(String::is_empty);
        // What was restored isn't being typed.
        if loaded.try_update_value(|l| std::mem::replace(l, true)) == Some(true) {
            let now = announcer.try_update_value(|a| a.changed(empty, when::now()));
            signal(now.flatten());
        }
    });
    on_cleanup(move || {
        let now = announcer.try_update_value(Announcer::stopped);
        if room.main.alive() {
            signal(now.flatten());
        }
    });

    let waiting = tray.wish;
    let send = move |()| {
        let body = draft.text.with_untracked(|text| trimmed(text).to_owned());
        let files = match untrack(move || tray.load()) {
            Load::Ready(files) => files,
            Load::Coming => {
                waiting.set(true);
                return;
            }
            // A second press takes it back. The effect below leads to the question.
            Load::Asking => {
                if waiting.get_untracked() {
                    tray.take_back();
                } else {
                    waiting.set(true);
                }
                return;
            }
            Load::Stuck => {
                problem.set(Some(STUCK.into()));
                return;
            }
        };
        match check(&body) {
            // Files need no words.
            Err(Unsendable::Empty) if !files.is_empty() => {}
            Err(Unsendable::Empty) => return,
            Err(Unsendable::TooLong(over)) => {
                problem.set(Some(format!("This is {over} characters too long.")));
                return;
            }
            Ok(()) => {}
        }
        if refusal.get_untracked().is_some() {
            return;
        }
        let message = SendMessage {
            channel: room.id(),
            mentions: known.with_untracked(|names| names.resolve(&body)),
            body,
            thread: thread_id(),
            reply_to: quoting.with_untracked(|q| q.as_ref().map(|q| q.id.clone())),
            attachments: files,
        };
        // A file belongs to one message, so the copy has only the words.
        let copied = also.get_untracked() && message.thread.is_some();
        let copied = copied && check(&message.body).is_ok();
        let copy = copied.then(|| SendMessage {
            thread: None,
            reply_to: None,
            attachments: vec![],
            ..message.clone()
        });
        let sent = draft.with_source(|source| outbox().send(message, source));
        if let Err(text) = sent {
            problem.set(Some(text));
            return;
        }
        problem.set(None);
        naming.close();
        quoting.set(None);
        also.set(false);
        draft.text.set(String::new());
        tray.take();
        // No draft has this revision, so none is cleared for the copy.
        if let Some(copy) = copy
            && let Err(text) = outbox().send(copy, ("", u64::MAX))
        {
            problem.set(Some(format!(
                "The reply is on its way, but not in the channel. {text}"
            )));
        }
        if let Some(line) = room
            .thread
            .get_untracked()
            .filter(|_| thread_id().is_some())
        {
            line.newest();
        } else {
            room.main.newest();
        }
    };
    // Leads to a question when it begins to hold the message up, and to the next
    // one after an answer. Not at other times: someone can be in the text.
    Effect::new(move |before: Option<(bool, usize)>| {
        let (wish, questions) = (waiting.get(), tray.questions());
        let (wished, asked) = before.unwrap_or_default();
        if wish && questions > 0 && (!wished || asked == 0 || questions < asked) {
            tray.focus_question();
        } else if wish && asked > 0 && questions == 0 {
            // Its buttons are gone, and the focus with them.
            if let Some(area) = node.get_untracked() {
                let _ = area.focus();
            }
        }
        (wish, questions)
    });
    // Otherwise half a sentence could leave with the last answer or the last file.
    Effect::new(move |before: Option<String>| {
        let text = draft.text.get();
        if before.is_some_and(|before| before != text) {
            tray.take_back();
        }
        text
    });
    Effect::new(move |_| {
        let load = tray.load();
        if waiting.get() && !matches!(load, Load::Coming | Load::Asking) {
            waiting.set(false);
            untrack(|| send(()));
        }
    });
    let attaches = Memo::new(move |_| {
        let channel = room.channel();
        channel.is_some_and(|channel| channel.permissions.has(Permission::AttachFiles))
    });
    let label = Signal::derive(move || {
        let title = room
            .channel()
            .map(|c| workspace().title(&c))
            .unwrap_or_default();
        if thread_id().is_some() {
            format!("Reply in the thread in {title}")
        } else {
            format!("Message {title}")
        }
    });
    let over = move || {
        draft.text.with(|text| match check(trimmed(text)) {
            Err(Unsendable::TooLong(over)) => Some(format!("{over} characters too long")),
            _ => None,
        })
    };
    let typing = move || {
        let people = room.typing(thread_id().as_ref());
        let names: Vec<String> = people.iter().map(|id| workspace().name(id)).collect();
        line(&names)
    };
    view! {
        <Waiting room thread=thread_id() />
        <div
            class="write"
            on:focusin=move |_| ask_readers()
            on:paste=move |event| {
                if attaches.get_untracked() {
                    tray.pasted(&event);
                }
            }
        >
            <p class="typing" aria-live="polite">
                {typing}
            </p>
            {move || {
                let quoted = quoting.get()?;
                let author = quoted.author.clone();
                Some(
                    view! {
                        <div class="quoting">
                            <p>
                                "Replying to " <strong>{move || workspace().name(&author)}</strong> ": "
                                {quoted.body.unwrap_or_default()}
                            </p>
                            <button class="button" type="button" on:click=move |_| quoting.set(None)>
                                "Cancel reply"
                            </button>
                        </div>
                    },
                )
            }}
            <Suggestions naming />
            {tray.draw()}
            <Show when=move || waiting.get()>
                <p class="hint" role="status">
                    {move || {
                        if tray.load() == Load::Asking {
                            "It is sent once you have answered the question about a file. "
                        } else {
                            "It is sent as soon as the files have arrived. "
                        }
                    }}
                    <button class="link" type="button" on:click=move |_| tray.take_back()>
                        "Don't send it yet"
                    </button>
                </p>
            </Show>
            {move || match refusal.get() {
                Some(refusal) => {
                    view! { <p class="refused">{refusal.message()}</p> }.into_any()
                }
                None => {
                    view! {
                        <Composer
                            label
                            draft=draft.text
                            on_send=Callback::new(send)
                            node
                            assist=naming.assist()
                        />
                        <div
                            class="tools"
                            role="group"
                            aria-label="Add to the text"
                            // The text keeps the focus, and a phone its keyboard.
                            on:mousedown=move |event| event.prevent_default()
                        >
                            <IconButton
                                icon=icons::SMILE
                                label="Add an emoji"
                                on_click=Callback::new(move |()| picking.set(true))
                                dialog=true
                            />
                            <IconButton
                                icon=icons::CODE
                                label="Code block"
                                on_click=Callback::new(move |()| naming.code())
                            />
                            <IconButton
                                icon=icons::AT
                                label="Mention someone"
                                on_click=Callback::new(move |()| naming.name('@'))
                            />
                            <Show when=has_channels>
                                <IconButton
                                    icon=icons::HASH
                                    label="Mention a channel"
                                    on_click=Callback::new(move |()| naming.name('#'))
                                />
                            </Show>
                            <Show when=move || attaches.get()>
                                <Pick tray />
                            </Show>
                        </div>
                        <Show when=move || thread_id().is_some()>
                            <label class="toggle">
                                <input
                                    type="checkbox"
                                    autocomplete="off"
                                    prop:checked=move || also.get()
                                    on:change=move |event| also.set(event_target_checked(&event))
                                />
                                <span>"Also send to the channel"</span>
                            </label>
                        </Show>
                    }
                        .into_any()
                }
            }}
            <p class="problem" role="alert">
                {move || problem.get().or_else(over)}
            </p>
        </div>
        <EmojiPicker
            open=picking
            on_choose=Callback::new(move |emoji: String| naming.insert(&emoji))
        />
    }
}

/// What the server hasn't confirmed yet, in order, below the messages.
#[component]
fn Waiting(room: Room, #[prop(optional_no_strip)] thread: Option<Id>) -> impl IntoView {
    let thread = StoredValue::new(thread);
    let own = Memo::new(move |_| {
        let channel = room.id();
        outbox().unsent().with(|unsent| {
            unsent
                .iter()
                .filter(|u| u.message.channel == channel)
                .filter(|u| thread.with_value(|t| *t == u.message.thread))
                .cloned()
                .collect::<Vec<Unsent>>()
        })
    });
    let row = move |unsent: Unsent| {
        let failed = unsent.failed.clone();
        let is_failed = failed.is_some();
        let (again, gone) = (unsent.clone(), unsent.id.clone());
        view! {
            <li class="unsent" class:failed=is_failed>
                <p dir="auto">{unsent.message.body}</p>
                {match unsent.message.attachments.len() {
                    0 => None,
                    1 => Some(view! { <p class="hint">"With one file"</p> }.into_any()),
                    n => Some(view! { <p class="hint">{format!("With {n} files")}</p> }.into_any()),
                }}
                {match failed {
                    None => view! { <p class="hint">"Sending…"</p> }.into_any(),
                    Some(reason) => {
                        view! {
                            <p class="problem">{reason}</p>
                            <div class="actions">
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| outbox().retry(&again)
                                >
                                    "Try again"
                                </button>
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| outbox().discard(&gone)
                                >
                                    "Discard"
                                </button>
                            </div>
                        }
                            .into_any()
                    }
                }}
            </li>
        }
    };
    view! {
        <Show when=move || own.with(|own| !own.is_empty())>
            <ul class="waiting" role="list" aria-label="Not sent yet">
                {move || own.get().into_iter().map(row).collect_view()}
            </ul>
        </Show>
    }
}
