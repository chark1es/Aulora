//! What people say about a card, and what happened to it.
use crate::{
    card::Whole,
    tools::{Tool, dialog},
};
use aulora_api::{
    Id,
    board::{Activity, AddComment, Comment, DeleteComment, EditComment, MAX_COMMENT},
    people::{Directory, Section},
};
use aulora_client_chat::{Names, Token, text::trimmed};
use aulora_web_identity::{act, moment, run};
use aulora_web_shell::{Rewrite, Route};
use aulora_web_ui::{Composer, Confirm, Dialog, For, Show, TextArea};
use aulora_web_workspace::{Naming, Suggestions, named, workspace};
use leptos::{html::Textarea, prelude::*, task::spawn_local};
use std::collections::BTreeSet;

/// Every member whose name the page knows.
fn known() -> Names {
    let people = workspace().members().with(|members| {
        let here = members.iter().filter(|(_, member)| member.is_some());
        here.map(|(id, _)| id.clone()).collect::<Vec<Id>>()
    });
    let named = |id: Id| (id.clone(), workspace().name(&id));
    Names {
        people: people.into_iter().map(named).collect(),
        ..Names::default()
    }
}

#[component]
pub fn Talk(whole: Whole) -> impl IntoView {
    let comments = Memo::new(move |_| {
        whole
            .read(|detail| detail.comments().to_vec())
            .unwrap_or_default()
    });
    let names = Memo::new(move |_| known());
    let may = Memo::new(move |_| whole.may(|rights, card| rights.comment(card).is_ok()));
    let (editing, deleting) = (
        RwSignal::new(None::<Comment>),
        RwSignal::new(None::<Comment>),
    );
    let rewriting = RwSignal::new(false);
    let heading = aulora_web_ui::fresh_id("comments");
    let row = move |comment: Comment| {
        let own = StoredValue::new(comment.clone());
        let author = comment.author.clone();
        let changes = Memo::new(move |_| {
            own.with_value(|own| whole.may(|rights, card| rights.change_comment(own, card).is_ok()))
        });
        let name = move || own.with_value(|own| workspace().name(&own.author));
        let body = comment.body.clone();
        view! {
            <li class="message">
                <div class="head">
                    <a class="by" href=Route::Person(author).to_string()>
                        {name}
                    </a>
                    <time>{moment(comment.at)}</time>
                    {(comment.updated_at > comment.at)
                        .then(|| view! { <span class="hint">"edited"</span> })}
                </div>
                {match body {
                    Some(body) => {
                        view! {
                            <div class="text">{move || names.with(|names| named(&body, names))}</div>
                        }
                            .into_any()
                    }
                    None => {
                        view! { <p class="gone">"This comment can't be read."</p> }.into_any()
                    }
                }}
                <Show when=move || changes.get()>
                    <div class="actions">
                        <button
                            class="link"
                            type="button"
                            aria-label=move || format!("Edit the comment of {}", name())
                            on:click=move |_| {
                                editing.set(Some(own.get_value()));
                                rewriting.set(true);
                            }
                        >
                            "Edit"
                        </button>
                        <button
                            class="link"
                            type="button"
                            aria-label=move || format!("Delete the comment of {}", name())
                            on:click=move |_| deleting.set(Some(own.get_value()))
                        >
                            "Delete"
                        </button>
                    </div>
                </Show>
            </li>
        }
    };
    view! {
        <section aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Comments"</h3>
            <Show when=move || may.get()>
                <Write whole />
            </Show>
            <Show when=move || comments.with(Vec::is_empty)>
                <p class="hint">"No comments yet."</p>
            </Show>
            <ol role="list" class="rows" aria-labelledby=heading.clone()>
                <For
                    each=move || comments.get()
                    key=|comment| (comment.id.clone(), comment.updated_at)
                    children=row
                />
            </ol>
            <Show when=move || whole.has_older()>
                <button class="button" type="button" on:click=move |_| whole.load_older()>
                    "Show older comments"
                </button>
            </Show>
            {dialog(
                whole.open,
                rewriting,
                Tool::Comment {
                    whole,
                    editing,
                    open: rewriting,
                },
            )}
            <DeleteDialog whole deleting />
        </section>
    }
}

fn too_long(text: &str) -> Option<String> {
    let over = text.chars().count().saturating_sub(MAX_COMMENT);
    (over > 0).then(|| format!("This is {over} characters too long."))
}

#[component]
fn Write(whole: Whole) -> impl IntoView {
    let shell = whole.open.shell;
    let draft = whole.draft("comment", "Comment on", None);
    let problem = RwSignal::new(None::<String>);
    let busy = StoredValue::new(false);
    let node = NodeRef::<Textarea>::new();
    // On a private board, only its members can be told. Elsewhere the server
    // finds whoever the name begins with.
    let private = Memo::new(move |_| {
        whole
            .open
            .read(|live| live.board().private.then(|| live.board().members.clone()))
            .flatten()
    });
    let found = RwSignal::new(BTreeSet::<Id>::new());
    let names = Memo::new(move |_| {
        let mut names = known();
        let people = private.get().or_else(|| {
            let known = names.people.iter().map(|(id, _)| id.clone());
            Some(found.with(|found| found.iter().cloned().chain(known).collect()))
        });
        let unique: BTreeSet<Id> = people.unwrap_or_default().into_iter().collect();
        names.people = unique
            .into_iter()
            .map(|id| (id.clone(), workspace().name(&id)))
            .collect();
        names
    });
    let wanted = Callback::new(move |token: Token| {
        if token.mark != '@' || private.with_untracked(Option::is_some) {
            return;
        }
        let query = token.query.trim().to_owned();
        spawn_local(async move {
            let question = Directory {
                section: Section::All,
                search: (!query.is_empty()).then_some(query),
                after: None,
            };
            let Ok(page) = shell.http().ask(&question).await else {
                return;
            };
            if found.is_disposed() {
                return;
            }
            let people: Vec<Id> = page.items.iter().map(|one| one.user.clone()).collect();
            workspace().meet(page.items);
            found.update(|found| found.extend(people));
        });
    });
    let naming = Naming::new(draft.text, node, names.into(), wanted);
    let send = move |()| {
        let typed = draft.text.get_untracked();
        let body = trimmed(&typed).to_owned();
        if body.is_empty() || busy.get_value() {
            return;
        }
        if let Some(long) = too_long(&body) {
            problem.set(Some(long));
            return;
        }
        problem.set(None);
        naming.close();
        busy.set_value(true);
        let command = AddComment {
            card: whole.id.get_value(),
            mentions: names.with_untracked(|names| names.resolve(&body).users),
            body: body.clone(),
        };
        spawn_local(async move {
            let sent = act(shell, &command).await.is_some();
            busy.try_set_value(false);
            // It stays until the server has it. More can be written by now.
            if sent && draft.text.try_with_untracked(|text| *text == typed) == Some(true) {
                draft.text.set(String::new());
            }
        });
    };
    view! {
        <div class="write">
            <Suggestions naming />
            <Composer
                label="Comment on this card"
                draft=draft.text
                on_send=Callback::new(send)
                node
                assist=naming.assist()
                action="Comment"
            />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
        </div>
    }
}

/// Loaded with the first use: see `tools.rs`.
#[component]
pub fn EditDialog(
    whole: Whole,
    editing: RwSignal<Option<Comment>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    Effect::new(move |_| {
        if !open.get() {
            editing.set(None);
        }
    });
    view! {
        <Dialog open title="Edit the comment">
            <EditForm whole editing open />
        </Dialog>
    }
}

/// It is kept like a draft until it is saved or discarded.
#[component]
fn EditForm(
    whole: Whole,
    editing: RwSignal<Option<Comment>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    let shell = whole.open.shell;
    let Some(own) = editing.get_untracked() else {
        return ().into_any();
    };
    let draft = whole.draft(&format!("edit:{}", own.id), "Change to a comment on", None);
    let rewrite = Rewrite::new(draft, own.body.unwrap_or_default());
    let id = StoredValue::new(own.id);
    let problem = RwSignal::new(None::<String>);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let body = rewrite.text.with_untracked(|text| trimmed(text).to_owned());
        if let Some(long) = too_long(&body) {
            problem.set(Some(long));
            return;
        }
        problem.set(None);
        let (comment, saved) = (id.get_value(), rewrite.when_saved());
        run(shell, EditComment { comment, body }, move |()| {
            saved();
            open.try_set(false);
        });
    };
    view! {
        <form on:submit=save>
            {rewrite
                .is_restored
                .then(|| {
                    view! { <p class="hint">"You began this change earlier. It isn't saved yet."</p> }
                })}
            <TextArea label="Comment" value=rewrite.text />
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

#[component]
fn DeleteDialog(whole: Whole, deleting: RwSignal<Option<Comment>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let chosen = StoredValue::new(None::<Id>);
    Effect::new(move |_| {
        if let Some(own) = deleting.get() {
            chosen.set_value(Some(own.id));
            deleting.set(None);
            open.set(true);
        }
    });
    view! {
        <Confirm
            open
            title="Delete the comment?"
            text="It can't be brought back."
            action="Delete"
            on_yes=Callback::new(move |()| {
                if let Some(comment) = chosen.get_value() {
                    run(whole.open.shell, DeleteComment { comment }, |()| {});
                }
            })
        />
    }
}

/// What happened lately. It is closed at first.
#[component]
pub fn History(whole: Whole) -> impl IntoView {
    let activity = Memo::new(move |_| {
        whole
            .read(|detail| detail.activity().to_vec())
            .unwrap_or_default()
    });
    let row = move |one: Activity| {
        let actor = one.actor;
        view! {
            <li>
                <strong>{move || workspace().name(&actor)}</strong>
                " · "
                {one.body.unwrap_or_else(|| "Something that can't be read".into())}
                " · "
                <time>{moment(one.at)}</time>
            </li>
        }
    };
    view! {
        <Show when=move || activity.with(|activity| !activity.is_empty())>
            <details>
                <summary>"Activity"</summary>
                <ul role="list" class="rows hint" aria-label="Activity">
                    <For each=move || activity.get() key=|one| one.id.clone() children=row />
                </ul>
            </details>
        </Show>
    }
}
