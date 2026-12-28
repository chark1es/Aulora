//! The text of a message with its formatting.
use aulora_api::{Id, chat::Mentions};
use aulora_client_chat::{Block, Names, Span, markup::parse, mentions::Named};
use aulora_web_shell::Route;
use aulora_web_workspace::workspace;
use leptos::prelude::*;

/// What the message mentions, under the names that they have now. Tracks them.
pub fn names_of(mentions: &Mentions) -> Names {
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

/// Draws a text. Tracks the names in it.
pub fn body(text: &str, mentions: &Mentions) -> AnyView {
    let me = workspace().shell().user().get();
    parse(text, &names_of(mentions))
        .into_iter()
        .map(|block| match block {
            Block::Code { text, .. } => {
                // It scrolls sideways, so the keyboard has to reach it.
                view! {
                    <pre tabindex="0" role="group" aria-label="Code">
                        <code>{text}</code>
                    </pre>
                }
                .into_any()
            }
            Block::Paragraph(list) => {
                view! { <p dir="auto">{spans(list, me.as_ref())}</p> }.into_any()
            }
        })
        .collect_view()
        .into_any()
}
