//! What happened to a note, and its earlier versions.
use crate::{actions::note_title, note::Page, write::Changes};
use aulora_api::{
    Code, Id,
    notes::{
        GetRevision, NoteHistory, NoteText, Revision, RevisionAction, RevisionEntry, UpdateNote,
    },
};
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Route, Shell, failed};
use aulora_web_ui::{Confirm, For, Show};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

const CHANGED: &str = "Someone else has just changed this text. Look at it again.";

fn action(action: RevisionAction) -> &'static str {
    match action {
        RevisionAction::Created => "Created",
        RevisionAction::Updated => "Changed",
        RevisionAction::Renamed => "Renamed",
        RevisionAction::Moved => "Moved",
        RevisionAction::Tagged => "Tags changed",
        RevisionAction::Archived => "Archived",
        RevisionAction::Restored => "Restored",
        RevisionAction::Deleted => "Deleted",
    }
}

pub fn history(shell: Shell, place: Place, id: Id) -> AnyView {
    let page = Page::new(shell, id.clone());
    let entries = RwSignal::new(None::<Vec<RevisionEntry>>);
    let problem = RwSignal::new(None::<String>);
    let title = Memo::new(move |_| {
        page.note
            .with(|note| note.as_ref().map(|note| note_title(&note.summary)))
    });
    Effect::new(move |_| {
        title.with(|_| ());
        page.gone.track();
        if place.visible.get() {
            shell.retitle();
        }
    });
    let newest = Memo::new(move |_| {
        page.note
            .with(|note| note.as_ref().map(|note| note.summary.revision))
    });
    // Every change of the note asks again, and an answer to an older question comes too late.
    let round = StoredValue::new(0_u32);
    let look = move || {
        round.update_value(|round| *round += 1);
        let own = round.get_value();
        let question = NoteHistory {
            note: page.id.get_value(),
        };
        spawn_local(async move {
            let found = shell.http().ask(&question).await;
            if round.try_get_value() != Some(own) {
                return;
            }
            match found {
                Ok(found) => {
                    entries.set(Some(found));
                    problem.set(None);
                }
                Err(failure) => problem.set(Some(failure.message)),
            }
        });
    };
    Effect::new(move |_| {
        if newest.get().is_some() {
            look();
        }
    });
    // Without the note itself nobody knows which changes there are.
    let why = move || page.problem.get().or_else(|| problem.get());
    let again = move || {
        if page.problem.with_untracked(Option::is_some) {
            page.load();
        } else {
            look();
        }
    };
    let edits = Memo::new(move |_| page.shelf.may(|rights| rights.edit().is_ok()));
    let row = move |entry: RevisionEntry| {
        view! { <Entry page entry newest edits /> }
    };
    let back = Route::Note(id).to_string();
    let shown = move || {
        if page.gone.get() {
            return view! {
                <div class="page">
                    <h1>"Not available"</h1>
                    <p>"This note doesn't exist, or you can't open it any more."</p>
                </div>
            }
            .into_any();
        }
        view! {
            <div class="page">
                <p>
                    <a href=back.clone()>"Back to the note"</a>
                </p>
                <h1>
                    {move || {
                        title.get().map_or_else(|| "History".into(), |t| format!("History of {t}"))
                    }}
                </h1>
                <p class="hint">"The last 100 changes are kept."</p>
                {failed(shell, why, again)}
                <Show when=move || entries.with(Option::is_none) && why().is_none()>
                    <p class="hint" role="status">
                        "Loading…"
                    </p>
                </Show>
                <ol role="list" class="rows" aria-label="Changes of this note">
                    <For
                        each=move || entries.get().unwrap_or_default()
                        key=|entry| entry.number
                        children=row
                    />
                </ol>
            </div>
        }
        .into_any()
    };
    shown.into_any()
}

#[component]
fn Entry(
    page: Page,
    entry: RevisionEntry,
    newest: Memo<Option<i64>>,
    edits: Memo<bool>,
) -> impl IntoView {
    let shell = page.shelf.shell;
    let number = entry.number;
    let open = RwSignal::new(false);
    let found = RwSignal::new(None::<Revision>);
    let problem = RwSignal::new(None::<String>);
    let asking = RwSignal::new(false);
    let look = move || {
        let question = GetRevision {
            note: page.id.get_value(),
            number,
        };
        spawn_local(async move {
            match shell.http().ask(&question).await {
                Ok(revision) => {
                    problem.try_set(None);
                    found.try_set(Some(revision));
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let toggle = move |_| {
        open.update(|open| *open = !*open);
        if open.get_untracked() && found.with_untracked(Option::is_none) {
            look();
        }
    };
    let changes = move || {
        let revision = found.get()?;
        let Some(after) = revision.after else {
            return Some(view! { <p class="hint">"This version can't be read."</p> }.into_any());
        };
        let before = revision.before.unwrap_or(NoteText {
            title: String::new(),
            body: String::new(),
            folder_id: None,
            tag_ids: vec![],
        });
        let renamed = (before.title != after.title).then(|| {
            let from = before.title.clone();
            view! {
                <p>
                    {(!from.is_empty()).then(|| view! { <del>{from}</del> " " })}
                    <strong>{after.title.clone()}</strong>
                </p>
            }
        });
        let text = (before.body != after.body)
            .then(|| view! { <Changes before=before.body after=after.body /> });
        Some(view! { {renamed} {text} }.into_any())
    };
    // The version after this change, over the note as it was when they were asked. Whatever
    // somebody has written since then isn't replaced unseen.
    let over = StoredValue::new(None::<i64>);
    let restore = Callback::new(move |()| {
        let after = found.with_untracked(|found| found.as_ref()?.after.clone());
        let (Some(after), Some(revision)) = (after, over.get_value()) else {
            return;
        };
        if newest.get_untracked() != Some(revision) {
            return shell.tell(CHANGED);
        }
        let note = page.id.get_value();
        let mut command = UpdateNote::new(note.clone(), revision);
        command.title = Some(after.title);
        command.body = Some(after.body);
        spawn_local(async move {
            match shell.live().run(&command).await {
                Ok(_) => {
                    shell.say("This version is the note's text again");
                    let from = Route::NoteHistory(note.clone());
                    shell.follow(Some(&from), &Route::Note(note));
                }
                Err(failure) if failure.code == Code::Conflict => shell.tell(CHANGED),
                Err(failure) => shell.tell(failure.message),
            }
        });
    });
    let actor = entry.actor;
    let can = move || {
        let there = found.with(|found| found.as_ref().is_some_and(|f| f.after.is_some()));
        edits.get() && there && newest.get() != Some(number)
    };
    view! {
        <li>
            <button
                class="link"
                type="button"
                aria-expanded=move || open.get().to_string()
                on:click=toggle
            >
                {action(entry.action)}
                " by "
                {move || workspace().name(&actor)}
                ", "
                {moment(entry.at)}
            </button>
            <Show when=move || open.get()>
                {failed(shell, move || problem.get(), look)}
                {changes}
                <Show when=can>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            over.set_value(newest.get_untracked());
                            asking.set(true);
                        }
                    >
                        "Bring this version back"
                    </button>
                </Show>
            </Show>
            <Confirm
                open=asking
                title="Bring this version back?"
                text="The note gets this title and text again. What it has now stays in the history."
                action="Bring it back"
                on_yes=restore
            />
        </li>
    }
}
