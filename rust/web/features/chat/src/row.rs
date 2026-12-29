//! One message in a timeline. Its parts are drawn apart, so that a reaction
//! doesn't redraw the text, and a button that was just pressed stays.
use crate::{
    actions::Actions,
    line::Line,
    linked::{has_link, under},
    room::Room,
    when,
};
use aulora_api::{
    Id,
    chat::{Message, Quote, React, System},
};
use aulora_client_chat::{
    authors::{Kind, kind},
    lines,
    unread::label,
};
use aulora_web_attachments::attached;
use aulora_web_identity::run;
use aulora_web_shell::Route;
use aulora_web_ui::{For, Show, icon, icons};
use aulora_web_workspace::{body, workspace};
use leptos::prelude::*;

/// Someone's name, with the color of their role beside it. Colors that people
/// choose can be hard to read, so they are never the color of the text.
#[component]
pub fn Author(user: Id) -> impl IntoView {
    let (named, colored) = (user.clone(), user.clone());
    let kind = kind(&user);
    let shown = view! {
        {move || {
            workspace()
                .color(&colored)
                .map(|color| view! { <span class="role-dot" style:background-color=color></span> })
        }}
        {move || workspace().name(&named)}
    };
    // A webhook is nobody whose page could be opened.
    let named = if kind == Some(Kind::Webhook) {
        view! { <span class="by">{shown}</span> }.into_any()
    } else {
        view! {
            <a class="by" href=Route::Person(user).to_string()>
                {shown}
            </a>
        }
        .into_any()
    };
    // Anyone with the right can call one like a member.
    let kind = kind.map(|kind| view! { " " <span class="tag">{kind.label()}</span> });
    view! { {named} {kind} }
}

pub fn row(room: Room, line: Line, actions: Actions, number: i64) -> AnyView {
    let Some(first) = line.message(number) else {
        return ().into_any();
    };
    let message = line.drawn(number, first.clone());
    let shell = room.shell;
    let lead = Memo::new(move |_| line.lead(number, shell.user().get().as_ref()));
    let part = move |read: fn(&Message) -> bool| Memo::new(move |_| message.with(read));
    let deleted = part(|m| m.deleted_at.is_some());
    let edited = part(|m| m.edited_at.is_some());
    let pinned = part(|m| m.pinned_at.is_some());
    let for_me = part(|m| m.mentions_me || m.mentions.everyone || m.mentions.here);
    let quote = Memo::new(move |_| message.with(|m| m.reply_to.clone()));
    let system = first.system.clone();
    let text = Memo::new(move |_| message.with(|m| (m.body.clone(), m.mentions.clone())));
    let linked = part(has_link);
    let files = Memo::new(move |_| message.with(|m| m.attachments.clone()));
    let has_files = Memo::new(move |_| files.with(|files| !files.is_empty()));
    let (author, at) = (first.author.clone(), first.at);
    let named = author.clone();
    let is_thread = line.thread().is_some();
    // Somebody can want these on the right: see `appearance.rs` of the settings.
    let own = system.is_none() && shell.user().get_untracked().as_ref() == Some(&author);

    let content = move || {
        if deleted.get() {
            return view! { <p class="gone">"Message deleted"</p> }.into_any();
        }
        if let Some(system) = &system {
            return happened(room, &author, system);
        }
        view! {
            {move || quote.get().map(|quote| quoted(room, quote))}
            <div class="text">
                {move || text.with(|(text, mentions)| body(text.as_deref().unwrap_or(""), mentions))}
            </div>
            {move || has_files.get().then(|| attached(files.into(), None))}
            <Show when=move || edited.get()>
                <span class="hint">"(edited)"</span>
            </Show>
            {move || linked.get().then(|| under(room.shell, message))}
            {reactions(room, message)}
            {(!is_thread).then(|| replies(room, message))}
        }
        .into_any()
    };
    view! {
        {move || {
            let lead = lead.get();
            let named = named.clone();
            view! {
                {lead.day.map(|day| view! { <p class="day">{day}</p> })}
                {lead.fresh.then(|| view! { <p class="fresh">"New"</p> })}
                {lead
                    .name
                    .then(|| {
                        view! {
                            <div class="head" class:own=own>
                                <Author user=named />
                                <time datetime=when::iso(at)>{when::time(at)}</time>
                                <Show when=move || pinned.get()>
                                    <span class="tag">"Pinned"</span>
                                </Show>
                            </div>
                        }
                    })}
            }
        }}
        <div class="message" class:own=own class:for-me=move || for_me.get()>
            {content}
            <Show when=move || !deleted.get()>
                <button
                    class="more"
                    type="button"
                    aria-haspopup="dialog"
                    aria-label=move || {
                        let author = message.with(|m| m.author.clone());
                        format!("Actions for the message by {}", workspace().name(&author))
                    }
                    on:click=move |_| actions.open(message.get_untracked())
                >
                    {icon(icons::MORE)}
                </button>
            </Show>
        </div>
    }
    .into_any()
}

fn quoted(room: Room, quote: Quote) -> impl IntoView {
    let author = quote.author.clone();
    let id = quote.id.clone();
    let href = Route::Message {
        channel: room.id(),
        message: quote.id,
    };
    let text = match quote.excerpt {
        None => "Message deleted".into(),
        Some(text) if text.is_empty() => "Earlier message".into(),
        Some(text) => text,
    };
    view! {
        <a
            class="quote"
            href=href.to_string()
            on:click=move |event| {
                // The address may be the same as the last time.
                event.prevent_default();
                room.go_to(id.clone());
            }
        >
            <strong>{move || workspace().name(&author)}</strong>
            " "
            {text}
        </a>
    }
}

/// A line that the server wrote.
fn happened(room: Room, author: &Id, system: &System) -> AnyView {
    let author = author.clone();
    let what = lines::happened(system)
        // Another feature draws its own later.
        .unwrap_or("did something that this version can't show");
    let link = system.target.clone().filter(|_| system.kind == "pin");
    view! {
        <p class="happened">
            {move || workspace().name(&author)} " " {what}
            {link
                .map(|id| {
                    view! {
                        ". "
                        <button class="link" type="button" on:click=move |_| room.go_to(id.clone())>
                            "Show it"
                        </button>
                    }
                })}
        </p>
    }
    .into_any()
}

fn reactions(room: Room, message: RwSignal<Message>) -> impl IntoView {
    let emojis = Memo::new(move |_| {
        message.with(|m| {
            m.reactions
                .iter()
                .map(|r| r.emoji.clone())
                .collect::<Vec<_>>()
        })
    });
    let allowed =
        Memo::new(move |_| message.with(|m| room.rights(|r| r.react(m).is_ok()) == Some(true)));
    let chip = move |emoji: String| {
        let own = emoji.clone();
        let one = Memo::new(move |_| {
            message.with(|m| {
                let found = m.reactions.iter().find(|r| r.emoji == own)?;
                Some((found.count, found.mine, found.users.clone()))
            })
        });
        let mine = move || one.with(|one| one.as_ref().is_some_and(|one| one.1));
        let count = move || one.with(|one| one.as_ref().map_or(0, |one| one.0));
        let shown = emoji.clone();
        let who = move || {
            one.with(|one| {
                let (count, _, users) = one.as_ref()?;
                let names: Vec<String> = users.iter().map(|u| workspace().name(u)).collect();
                let others = (*count as usize).saturating_sub(names.len());
                Some(match others {
                    0 => format!("{shown} {}", names.join(", ")),
                    _ => format!("{shown} {} and {others} more", names.join(", ")),
                })
            })
        };
        let text = emoji.clone();
        view! {
            <button
                class="chip"
                type="button"
                aria-pressed=move || mine().to_string()
                aria-label=who.clone()
                title=who
                disabled=move || !allowed.get()
                on:click=move |_| {
                    let on = !one.with_untracked(|one| one.as_ref().is_some_and(|one| one.1));
                    let message = message.with_untracked(|m| m.id.clone());
                    let emoji = emoji.clone();
                    if on {
                        aulora_web_workspace::emojis().used(&emoji);
                    }
                    run(room.shell, React { message, emoji, on }, |()| {});
                }
            >
                <span aria-hidden="true">{text}</span>
                " "
                {move || count().to_string()}
            </button>
        }
    };
    view! {
        <Show when=move || emojis.with(|e| !e.is_empty())>
            <div class="chips">
                <For each=move || emojis.get() key=Clone::clone let(emoji)>
                    {chip(emoji)}
                </For>
            </div>
        </Show>
    }
}

fn replies(room: Room, message: RwSignal<Message>) -> impl IntoView {
    let replies = Memo::new(move |_| message.with(|m| m.replies.clone()));
    move || {
        let found = replies.get()?;
        let root = message.with_untracked(|m| m.id.clone());
        let route = Route::Thread {
            channel: room.id(),
            root,
        };
        let count = if found.count == 1 {
            "1 reply".to_owned()
        } else {
            format!("{} replies", found.count)
        };
        let people = found.people.clone();
        Some(view! {
            <a class="replies" href=route.to_string()>
                {count}
                <span class="hint">
                    " from "
                    {move || {
                        let names: Vec<_> = people.iter().map(|p| workspace().name(p)).collect();
                        names.join(", ")
                    }}
                    ", last "
                    {when::short(found.last_at)}
                </span>
            </a>
        })
    }
}

/// For lists outside of a channel, such as pins and search results.
pub fn card(message: &Message, place: Option<String>, open: Callback<Id>) -> AnyView {
    let (id, author, at) = (message.id.clone(), message.author.clone(), message.at);
    let count = message.replies.as_ref().map(|r| label(r.count));
    let is_deleted = message.deleted_at.is_some();
    let (text, mentions) = (
        message.body.clone().unwrap_or_default(),
        message.mentions.clone(),
    );
    view! {
        <article class="card">
            <div class="head">
                <Author user=author />
                <time datetime=when::iso(at)>{when::short(at)}</time>
                {place.map(|place| view! { <span class="hint">{place}</span> })}
            </div>
            {if is_deleted {
                view! { <p class="gone">"Message deleted"</p> }.into_any()
            } else {
                view! { <div class="text clamp">{move || body(&text, &mentions)}</div> }.into_any()
            }}
            <div class="actions">
                <button class="button" type="button" on:click=move |_| open.run(id.clone())>
                    "Show"
                </button>
                {count.map(|count| view! { <span class="hint">{count} " in the thread"</span> })}
            </div>
        </article>
    }
    .into_any()
}
