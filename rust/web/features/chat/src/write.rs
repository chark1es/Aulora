//! Writing: the composer with its draft, names to choose from, the message
//! that is quoted, and what is still on its way.
use crate::{
    actions::Actions,
    outbox::outbox,
    parcel::{Field, WaitingForFiles, Written},
    room::Room,
    when,
};
use aulora_api::{
    Id,
    access::{EVERYONE, Permission, Readers},
    chat::SendMessage,
};
use aulora_client_chat::{
    Announcer, Names, Refusal, Unsent,
    mentions::READERS_STAY,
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
    /// Of the next message. One that waits for its files has taken its own along.
    tray: RwSignal<Tray>,
) -> impl IntoView {
    let shell = room.shell;
    let root = StoredValue::new(thread);
    let thread_id = move || root.get_value();
    let slot = thread_id().map(|id| id.to_string()).unwrap_or_default();
    let draft = Draft::new(shell, chat_stream(&room.id()), slot);
    room.parcels.restore(room, thread_id().as_ref(), draft);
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
    let asking = StoredValue::new(false);
    // When the question was asked whose answer is here.
    let asked = StoredValue::new(None::<i64>);
    let ask_readers = move || {
        let now = when::now();
        let is_new = |at: i64| now.abs_diff(at) < READERS_STAY;
        if asking.get_value() || asked.get_value().is_some_and(is_new) {
            return;
        }
        asking.set_value(true);
        let channel = room.id();
        spawn_local(async move {
            let found = shell.http().ask(&Readers { channel }).await;
            asking.try_set_value(false);
            // Without an answer, the last one stays.
            if let Ok(found) = found {
                asked.try_set_value(Some(now));
                readers.try_set(Some(found));
            }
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

    let send = move |()| {
        let body = draft.text.with_untracked(|text| trimmed(text).to_owned());
        let own = tray.get_untracked();
        let load = untrack(|| own.load());
        if load == Load::Stuck {
            problem.set(Some(STUCK.into()));
            return;
        }
        match check(&body) {
            // Files need no words.
            Err(Unsendable::Empty) if load != Load::Ready(vec![]) => {}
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
            attachments: vec![],
        };
        let copies = also.get_untracked() && message.thread.is_some();
        if let Load::Ready(files) = load {
            let message = SendMessage {
                attachments: files,
                ..message
            };
            let sent = draft.with_source(|source| outbox().send(message, copies, source));
            if let Err(text) = sent {
                problem.set(Some(text));
                return;
            }
            own.take();
        } else {
            // It waits on its own, and the next one can be written meanwhile.
            let written = Written {
                message,
                also: copies,
                quoting: quoting.get_untracked(),
            };
            room.parcels.wait(room, own, written);
            tray.set(room.parcels.tray(room));
        }
        problem.set(None);
        naming.close();
        quoting.set(None);
        also.set(false);
        draft.text.set(String::new());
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
    let field = Field {
        draft,
        node,
        tray,
        quoting,
        also,
    };
    view! {
        <Waiting room thread=thread_id() field />
        <WaitingForFiles room thread=thread_id() field />
        <div
            class="write"
            on:focusin=move |_| ask_readers()
            on:paste=move |event| {
                if attaches.get_untracked() {
                    tray.get_untracked().pasted(&event);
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
            {move || tray.get().draw()}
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
                                {move || view! { <Pick tray=tray.get() /> }}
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
fn Waiting(
    room: Room,
    #[prop(optional_no_strip)] thread: Option<Id>,
    field: Field,
) -> impl IntoView {
    let field_is_empty = field.is_empty();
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
        let words = StoredValue::new((unsent.id.clone(), unsent.message.body.clone()));
        let has_words = !unsent.message.body.is_empty();
        // Its files can be gone from the server, and then no other try helps.
        let change = move |_| {
            let (id, body) = words.get_value();
            outbox().discard(&id);
            field.draft.text.set(body);
            if let Some(area) = field.node.get_untracked() {
                let _ = area.focus();
            }
        };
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
                                <Show when=move || has_words && field_is_empty.get()>
                                    <button class="button" type="button" on:click=change>
                                        "Change it"
                                    </button>
                                </Show>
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
