//! Writing: the composer with its draft, names to choose from, the message
//! that is quoted, and what is still on its way.
use crate::{
    actions::Actions,
    draft::Draft,
    outbox::{Unsent, outbox},
    room::Room,
    when,
};
use aulora_api::{
    Id,
    access::{EVERYONE, Readers},
    chat::SendMessage,
};
use aulora_client_chat::{
    Announcer, Names, Refusal, Token,
    mentions::{complete, suggest, token},
    text::{Unsendable, check, from_utf16, to_utf16},
    typing::line,
};
use aulora_web_ui::{Assist, Composer, fresh_id};
use aulora_web_workspace::{chat_stream, workspace};
use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*, task::spawn_local};
use std::time::Duration;

const SUGGESTIONS: usize = 8;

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

/// What can stand after this mark, in the order of a list.
fn choices(names: &Names, mark: char) -> Vec<(String, &'static str)> {
    let list = |list: &[(Id, String)], kind| -> Vec<(String, &'static str)> {
        list.iter().map(|(_, name)| (name.clone(), kind)).collect()
    };
    if mark == '#' {
        return [
            list(&names.channels, "channel"),
            list(&names.categories, "category"),
        ]
        .concat();
    }
    let mut all = [list(&names.people, "person"), list(&names.roles, "role")].concat();
    if names.everyone {
        all.push(("everyone".into(), "all who can read this"));
        all.push(("here".into(), "all who are online"));
    }
    all
}

#[component]
pub fn Writer(
    room: Room,
    /// The first message of the thread that this writes in.
    #[prop(optional_no_strip)]
    thread: Option<Id>,
    actions: Actions,
    node: NodeRef<Textarea>,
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
    let open = RwSignal::new(None::<(Token, usize)>);
    let found = Memo::new(move |_| {
        let Some((token, _)) = open.get() else {
            return vec![];
        };
        let all = known.with(|names| choices(names, token.mark));
        let best = suggest(&token.query, all.iter().map(|c| c.0.as_str()), SUGGESTIONS);
        best.into_iter()
            .map(|at| all[at].clone())
            .collect::<Vec<_>>()
    });
    let chosen = RwSignal::new(0_usize);
    let list = fresh_id("names");
    let list = StoredValue::new(list);
    let option_id = move |at: usize| list.with_value(|list| format!("{list}-{at}"));
    let accept = move |at: usize| {
        let Some((token, caret)) = open.get_untracked() else {
            return;
        };
        let Some((name, _)) = found.with_untracked(|f| f.get(at).cloned()) else {
            return;
        };
        let (text, caret) = draft
            .text
            .with_untracked(|text| complete(text, caret.min(text.len()), &token, &name));
        let caret = u32::try_from(to_utf16(&text, caret)).unwrap_or(u32::MAX);
        open.set(None);
        if let Some(area) = node.get_untracked() {
            area.set_value(&text);
            let _ = area.focus();
            let _ = area.set_selection_range(caret, caret);
        }
        draft.text.set(text);
    };
    let caret = move |units: u32| {
        let next = draft.text.with_untracked(|text| {
            let caret = from_utf16(text, units as usize);
            token(text, caret).map(|token| (token, caret))
        });
        if next.is_some() {
            ask_readers();
        }
        if open.with_untracked(|open| *open != next) {
            chosen.set(0);
            open.set(next);
        }
    };
    let key = move |event: KeyboardEvent| {
        let count = found.with_untracked(Vec::len);
        if count == 0 || event.is_composing() {
            return false;
        }
        match event.key().as_str() {
            "ArrowDown" => chosen.update(|at| *at = (*at + 1) % count),
            "ArrowUp" => chosen.update(|at| *at = (*at + count - 1) % count),
            "Enter" | "Tab" if !event.shift_key() => accept(chosen.get_untracked()),
            "Escape" => open.set(None),
            _ => return false,
        }
        true
    };
    let assist = Assist {
        key: Callback::new(key),
        caret: Callback::new(caret),
        list: Signal::derive(move || found.with(|f| !f.is_empty()).then(|| list.get_value())),
        chosen: Signal::derive(move || {
            found
                .with(|f| !f.is_empty())
                .then(|| option_id(chosen.get()))
        }),
    };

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
        let body = draft.text.get_untracked();
        match check(&body) {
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
        let copy = (also.get_untracked() && message.thread.is_some()).then(|| SendMessage {
            thread: None,
            reply_to: None,
            ..message.clone()
        });
        let sent = draft.with_source(|source| outbox().send(message, source));
        if let Err(text) = sent {
            problem.set(Some(text));
            return;
        }
        problem.set(None);
        open.set(None);
        quoting.set(None);
        also.set(false);
        draft.text.set(String::new());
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
        draft.text.with(|text| match check(text) {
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
        <div class="write" on:focusin=move |_| ask_readers()>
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
            <Show when=move || found.with(|f| !f.is_empty())>
                <ul class="names" role="listbox" aria-label="Suggestions" id=list.get_value()>
                    {move || {
                        found
                            .get()
                            .into_iter()
                            .enumerate()
                            .map(|(at, (name, kind))| {
                                view! {
                                    <li
                                        id=option_id(at)
                                        role="option"
                                        aria-selected=move || (chosen.get() == at).to_string()
                                        on:mousedown=move |event| {
                                            // The text keeps the focus.
                                            event.prevent_default();
                                            accept(at);
                                        }
                                    >
                                        {name}
                                        " "
                                        <span class="hint">{kind}</span>
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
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
                            assist
                        />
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
