//! Texts with their formatting: messages, comments and longer documents.
use crate::workspace;
use aulora_api::{Id, chat::Mentions};
use aulora_client_chat::{
    Block, Names, Span,
    document::{self, Piece, Tick},
    markup::parse,
    mentions::Named,
};
use aulora_web_shell::Route;
use leptos::prelude::*;

/// What the message mentions, under the names that they have now. Tracks them.
fn names_of(mentions: &Mentions) -> Names {
    let workspace = workspace();
    let list = |ids: &[Id], name: &dyn Fn(&Id) -> Option<String>| -> Vec<(Id, String)> {
        ids.iter()
            .filter_map(|id| Some((id.clone(), name(id)?)))
            .collect()
    };
    Names {
        people: list(&mentions.users, &|id| Some(workspace.name(id))),
        roles: list(&mentions.roles, &|id| {
            workspace.roles().with(|roles| {
                let role = roles.iter().find(|role| role.id == *id)?;
                Some(role.name.clone())
            })
        }),
        channels: list(&mentions.channels, &|id| workspace.channel(id)?.name),
        categories: list(&mentions.categories, &|id| {
            workspace.categories().with(|categories| {
                let category = categories.iter().find(|category| category.id == *id)?;
                Some(category.name.clone())
            })
        }),
        everyone: mentions.everyone,
        here: mentions.here,
    }
}

fn spans(list: Vec<Span>, me: Option<&Id>) -> AnyView {
    list.into_iter()
        .map(|span| match span {
            Span::Text(text) => text.into_any(),
            Span::Code(text) => view! { <code>{text}</code> }.into_any(),
            Span::Bold(inner) => view! { <strong>{spans(inner, me)}</strong> }.into_any(),
            Span::Italic(inner) => view! { <em>{spans(inner, me)}</em> }.into_any(),
            Span::Link(address) => {
                let text = address.clone();
                view! {
                    <a href=address target="_blank" rel="noopener noreferrer">
                        {text}
                    </a>
                }
                .into_any()
            }
            Span::Name { text, named } => name(text, named, me),
        })
        .collect_view()
        .into_any()
}

fn name(text: String, named: Named, me: Option<&Id>) -> AnyView {
    let mine = match &named {
        Named::People(ids) => me.is_some_and(|me| ids.contains(me)),
        Named::Everyone | Named::Here => true,
        _ => false,
    };
    let link = match named {
        Named::People(ids) => ids.into_iter().next().map(Route::Person),
        Named::Channel(id) => Some(Route::Channel(id)),
        _ => None,
    };
    match link {
        Some(route) => view! {
            <a class="name" class:mine=mine href=route.to_string()>
                {text}
            </a>
        }
        .into_any(),
        None => view! {
            <span class="name" class:mine=mine>
                {text}
            </span>
        }
        .into_any(),
    }
}

/// Draws a message. Tracks the names in it.
pub fn body(text: &str, mentions: &Mentions) -> AnyView {
    named(text, &names_of(mentions))
}

/// Draws a text in which only these names are names.
pub fn named(text: &str, names: &Names) -> AnyView {
    let me = workspace().shell().user().get();
    parse(text, names)
        .into_iter()
        .map(|block| match block {
            Block::Code { text, .. } => code(text),
            Block::Paragraph(list) => {
                view! { <p dir="auto">{spans(list, me.as_ref())}</p> }.into_any()
            }
        })
        .collect_view()
        .into_any()
}

fn code(text: String) -> AnyView {
    // It scrolls sideways, so the keyboard has to reach it.
    view! {
        <pre tabindex="0" role="group" aria-label="Code">
            <code>{text}</code>
        </pre>
    }
    .into_any()
}

/// Draws a longer text, such as a note or the description of a card. Its
/// headings begin below `level`. `on_tick` gets each click on a box, unless the
/// reader may not change the text.
pub fn document(text: &str, level: u8, on_tick: Option<Callback<Tick>>) -> AnyView {
    document::parse(text)
        .into_iter()
        .map(|piece| match piece {
            Piece::Heading { level: own, text } => heading(level + own, text),
            Piece::Paragraph(text) => view! { <p dir="auto">{spans(text, None)}</p> }.into_any(),
            Piece::Code { text, .. } => code(text),
            Piece::Quote(text) => {
                view! { <blockquote dir="auto">{spans(text, None)}</blockquote> }.into_any()
            }
            Piece::Divider => view! { <hr /> }.into_any(),
            Piece::List { ordered, items } => {
                let items = items
                    .into_iter()
                    .map(|item| line(item, on_tick))
                    .collect_view();
                if ordered {
                    view! { <ol>{items}</ol> }.into_any()
                } else {
                    view! { <ul>{items}</ul> }.into_any()
                }
            }
        })
        .collect_view()
        .into_any()
}

fn line(item: document::Item, on_tick: Option<Callback<Tick>>) -> AnyView {
    let depth = item.depth.to_string();
    let Some(tick) = item.tick else {
        return view! {
            <li dir="auto" style=("--depth", depth)>
                {spans(item.text, None)}
            </li>
        }
        .into_any();
    };
    view! {
        <li class="ticked" style=("--depth", depth)>
            <label class="toggle">
                <input
                    type="checkbox"
                    autocomplete="off"
                    prop:checked=tick.done
                    disabled=on_tick.is_none()
                    on:change=move |_| {
                        if let Some(on_tick) = on_tick {
                            on_tick.run(tick);
                        }
                    }
                />
                <span dir="auto">{spans(item.text, None)}</span>
            </label>
        </li>
    }
    .into_any()
}

/// A page has its own headings above these.
fn heading(level: u8, text: Vec<Span>) -> AnyView {
    let words = spans(text, None);
    macro_rules! heading {
        ($tag:ident) => {
            view! {
                <$tag class="heading" dir="auto">
                    {words}
                </$tag>
            }
            .into_any()
        };
    }
    match level {
        0..=2 => heading!(h2),
        3 => heading!(h3),
        4 => heading!(h4),
        5 => heading!(h5),
        _ => heading!(h6),
    }
}
