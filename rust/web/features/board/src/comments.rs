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
use aulora_client_board::Detail;
use aulora_client_chat::{Names, Token, text::trimmed};
use aulora_web_identity::{act, moment, run};
use aulora_web_shell::{Rewrite, Route, Shell};
use aulora_web_ui::{Composer, Dialog, For, Question, Show, TextArea};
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
    let (looks, asked) = (RwSignal::new(false), RwSignal::new(None::<String>));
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
        asked.set(Some(token.query.trim().to_owned()));
        looks.set(true);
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
        let forgets = draft.forgets();
        spawn_local(async move {
            let sent = act(shell, &command).await.is_some();
            busy.try_set_value(false);
            if !sent {
                return;
            }
            // It stays until the server has it. More can be written by now.
            match draft.text.try_with_untracked(|text| *text == typed) {
                Some(true) => draft.text.set(String::new()),
                Some(false) => {}
                // The card was closed meanwhile, and can be open again.
                None => forgets(),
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
            {dialog(whole.open, looks, Tool::Names { shell, asked, found })}
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
        </div>
    }
}

/// Asks the server whose name begins with what is `asked`, and draws nothing. Loaded with
/// the first `@`: see `tools.rs`.
pub fn look_for(shell: Shell, asked: RwSignal<Option<String>>, found: RwSignal<BTreeSet<Id>>) {
    Effect::new(move |_| {
        let Some(query) = asked.get() else { return };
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
    let rewrite = Rewrite::new(draft, own.body.clone().unwrap_or_default());
    // Nobody knows any more what it said when they began, so they see what it says now.
    let earlier = move || {
        let now = rewrite.before.get();
        let body = Some(now).filter(|now| rewrite.is_restored.get() && !now.is_empty())?;
        Some(view! {
            <p class="hint">
                "You began this change earlier. It isn't saved yet. The comment says now:"
            </p>
            <p class="text">{body}</p>
        })
    };
    // What the text goes over: the comment as someone saw it last.
    let seen = RwSignal::new(own);
    let now = move || {
        let id = seen.with(|own| own.id.clone());
        let find = |detail: &Detail| detail.comments().iter().find(|own| own.id == id).cloned();
        whole.read(find).flatten()
    };
    // Also if a dialog of this comment that is closed has sent it.
    let saving = move || rewrite.sent.with(Option::is_some);
    // Whether something was written after the last one that is saved.
    let left = RwSignal::new(false);
    Effect::new(move |last: Option<Option<String>>| {
        let now = rewrite.sent.get();
        if let Some(last) = last.flatten().filter(|_| now.is_none()) {
            let is_saved = rewrite.before.with_untracked(|before| *before == last);
            left.set(is_saved && rewrite.is_changed.get_untracked());
        }
        now
    });
    // The same person can have changed it on another device, or a manager.
    let theirs = Memo::new(move |_| {
        let now = now()?;
        let newer = seen.with(|seen| now.revision > seen.revision);
        let body = now.body.filter(|_| newer)?;
        let is_it = |own: &String| trimmed(own) == body;
        // The page can hear of one's own change before its answer.
        let is_own = rewrite.sent.with(|sent| sent.as_ref().is_some_and(is_it));
        let is_known = is_own || rewrite.before.with(is_it) || rewrite.text.with(is_it);
        (!is_known).then_some(body)
    });
    let problem = RwSignal::new(None::<String>);
    let said = move || {
        if saving() {
            "Saving…"
        } else if left.get() && rewrite.is_changed.get() {
            "The comment is saved. What you wrote since then isn't."
        } else {
            ""
        }
    };
    let send = move || {
        // One after the other. What is typed meanwhile stays in the field.
        if untrack(saving) {
            return;
        }
        let body = rewrite.text.with_untracked(|text| trimmed(text).to_owned());
        if let Some(long) = too_long(&body) {
            problem.set(Some(long));
            return;
        }
        problem.set(None);
        let (comment, revision) = seen.with_untracked(|seen| (seen.id.clone(), seen.revision));
        // Its text is as they saw it, or else there is a question.
        let now = untrack(now).map_or(0, |now| now.revision);
        let command = EditComment {
            comment,
            revision: now.max(revision),
            body,
        };
        let sending = rewrite.sends();
        spawn_local(async move {
            if let Some(revision) = act(shell, &command).await {
                // What was typed since goes over this one.
                seen.try_update(|seen| seen.revision = revision);
                if sending.done() {
                    open.try_set(false);
                }
            }
        });
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if theirs.with_untracked(Option::is_none) {
            send();
        }
    };
    let replace = move |_| {
        if let Some(now) = untrack(now) {
            rewrite.before.set(now.body.clone().unwrap_or_default());
            seen.set(now);
            send();
        }
    };
    let leave = move |_| {
        rewrite.forget();
        open.set(false);
    };
    view! {
        <form on:submit=save>
            {earlier} <TextArea label="Comment" value=rewrite.text />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <p class="hint" role="status">
                {said}
            </p>
            <Show
                when=move || theirs.with(Option::is_some)
                fallback=move || {
                    view! {
                        <div class="actions">
                            <button class="button primary" type="submit">
                                "Save"
                            </button>
                            <Show when=move || rewrite.is_changed.get()>
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| rewrite.discard()
                                >
                                    "Discard my changes"
                                </button>
                            </Show>
                        </div>
                    }
                }
            >
                <div class="theirs" role="status">
                    <p>"This comment was changed somewhere else meanwhile. It says now:"</p>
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

#[component]
fn DeleteDialog(whole: Whole, deleting: RwSignal<Option<Comment>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let chosen = StoredValue::new(None::<(Id, i64)>);
    Effect::new(move |_| {
        if let Some(own) = deleting.get() {
            chosen.set_value(Some((own.id, own.revision)));
            deleting.set(None);
            open.set(true);
        }
    });
    view! {
        <Question
            open
            title="Delete the comment?"
            text="It can't be brought back."
            action="Delete"
            about=Callback::new(move |()| chosen.get_value())
            on_yes=Callback::new(move |seen: Option<(Id, i64)>| {
                if let Some((comment, revision)) = seen {
                    let revision = Some(revision);
                    run(whole.open.shell, DeleteComment { comment, revision }, |()| {});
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
